use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use serde_json::Value;

use crate::db::repo::{EventLinkRecord, TickerRecord};
use crate::error::{SourceErrorRecord, format_source_warning};
use crate::service::{
    FredSeriesSummary, MacroRegimeReport, MacroSection, SyncStatusReport, TickerDossier,
    WatchlistScanRow,
};
use crate::sources::polymarket::{MACRO_MARKET_CATEGORIES, PredictionMarketCandidate};
use crate::sources::{
    canonicalize_news_url, decode_html_entities, is_duplicate_headline, normalize_headline_tokens,
    strip_html_tags,
};
use crate::stats::{
    CompactTable, InsiderStats, LinkedMarketStats, MarketQuoteStats, MetricStatus,
    PredictionMarketsStats, RecentFilingsStats, ScanChanges,
};

const MISSING: &str = "Not reported";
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
) -> usize {
    let mut formatted = format_headlines(items);
    if let Some(max_items) = limit {
        formatted.truncate(max_items);
    }
    for h in &formatted {
        writeln!(out, "  - {}", h.line).unwrap();
        append_url_line(out, "    ", h.url.as_deref(), show_urls);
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
    let decoded = decode_html_entities(&strip_html_tags(raw));
    let no_tags = strip_html_tags(&decoded);

    let mut normalized = String::with_capacity(no_tags.len());
    for ch in no_tags.chars() {
        match ch {
            '\u{2018}' | '\u{2019}' => normalized.push('\''),
            '\u{201c}' | '\u{201d}' => normalized.push('"'),
            '\u{2013}' | '\u{2014}' => normalized.push('-'),
            '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{feff}' => {}
            c if c.is_control() || c.is_whitespace() => normalized.push(' '),
            c => normalized.push(c),
        }
    }

    normalized
        .split_whitespace()
        .filter(|tok| {
            let trimmed = tok
                .trim_matches(|c: char| {
                    matches!(
                        c,
                        '(' | ')' | '[' | ']' | '"' | '\'' | '<' | '>' | ',' | '.'
                    )
                })
                .to_ascii_lowercase();
            !trimmed.starts_with("http://")
                && !trimmed.starts_with("https://")
                && !trimmed.starts_with("www.")
        })
        .collect::<Vec<_>>()
        .join(" ")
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
    const MINOR_WORDS: &[&str] = &["a", "an", "and", "at", "by", "for", "in", "of", "on", "or", "the", "to"];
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

pub(crate) fn render_dossier(d: &TickerDossier, show_urls: bool) -> String {
    let mut out = String::new();
    writeln!(out, "{} ({})", d.name, d.symbol).unwrap();
    writeln!(out, "As of {}", fmt_timestamp(&d.as_of_utc)).unwrap();
    append_data_status(&mut out, &d.source_errors);

    writeln!(
        out,
        "\nKEY SIGNALS — factual indicators, not a recommendation"
    )
    .unwrap();
    writeln!(out, "  Crowd attention   {}", attention_signal(d)).unwrap();
    writeln!(out, "  Positioning       {}", positioning_signal(d)).unwrap();
    writeln!(out, "  Cash / insiders   {}", insider_signal(d)).unwrap();
    writeln!(out, "  Valuation         {}", valuation_signal(d)).unwrap();

    if !d.empirical_flags.is_empty() {
        writeln!(out, "\nSIGNAL DETAILS").unwrap();
        for flag in &d.empirical_flags {
            writeln!(out, "  - {}", human_flag(flag)).unwrap();
        }
    }

    if let Some(changes) = &d.changes_since_last_scan {
        out.push_str(&render_scan_changes(changes));
    }

    append_market_quote(&mut out, &d.market_context.quote);

    let v = &d.market_context.valuation;
    writeln!(
        out,
        "\nVALUATION [{}]{}",
        metric_status(v.status),
        fmt_as_of(v.as_of.as_deref())
    )
    .unwrap();
    writeln!(
        out,
        "  Market cap        {}",
        fmt_opt_compact_usd(v.market_cap_usd)
    )
    .unwrap();
    writeln!(
        out,
        "  Enterprise value  {}",
        fmt_opt_compact_usd(v.enterprise_value_usd)
    )
    .unwrap();
    writeln!(
        out,
        "  P/E               {} · 5y median {} · {}",
        fmt_opt_f64(v.pe_ttm, 1),
        fmt_opt_f64(v.pe_ttm_5y_median, 1),
        fmt_opt_pctl(v.pe_ttm_5y_pctl)
    )
    .unwrap();
    writeln!(out, "  Forward P/E       {}", fmt_opt_f64(v.forward_pe, 1)).unwrap();
    writeln!(
        out,
        "  Price / book      {} · 5y median {} · {}",
        fmt_opt_f64(v.pb, 1),
        fmt_opt_f64(v.pb_5y_median, 1),
        fmt_opt_pctl(v.pb_5y_pctl)
    )
    .unwrap();
    writeln!(
        out,
        "  EV / EBITDA       {} · 5y median {} · {}",
        fmt_opt_f64(v.ev_ebitda, 1),
        fmt_opt_f64(v.ev_ebitda_5y_median, 1),
        fmt_opt_pctl(v.ev_ebitda_5y_pctl)
    )
    .unwrap();
    writeln!(out, "  FCF yield         {}", fmt_opt_pct(v.fcf_yield_pct)).unwrap();
    writeln!(
        out,
        "  Operating margin  {}",
        fmt_opt_pct(v.operating_margin_ttm_pct)
    )
    .unwrap();
    writeln!(
        out,
        "  Net cash / cap    {}",
        fmt_opt_pct(v.net_cash_pct_mcap)
    )
    .unwrap();
    writeln!(
        out,
        "  Gross buyback     {}",
        fmt_opt_pct(v.gross_buyback_yield_pct)
    )
    .unwrap();
    writeln!(
        out,
        "  Share change YoY  {}",
        fmt_opt_signed_pct(v.net_diluted_share_chg_yoy_pct)
    )
    .unwrap();
    append_reason(&mut out, v.reason.as_deref());

    let r = &d.market_context.analyst_ratings;
    writeln!(
        out,
        "\nANALYST CONSENSUS [{}]{}",
        metric_status(r.status),
        fmt_as_of(r.as_of.as_deref())
    )
    .unwrap();
    writeln!(out, "  Strong buy / buy / hold / sell / strong sell").unwrap();
    writeln!(
        out,
        "  Counts             {} / {} / {} / {} / {}",
        fmt_opt_i64(r.strong_buy),
        fmt_opt_i64(r.buy),
        fmt_opt_i64(r.hold),
        fmt_opt_i64(r.sell),
        fmt_opt_i64(r.strong_sell)
    )
    .unwrap();
    writeln!(
        out,
        "  Buy / sell        {} / {} · monthly change {}",
        fmt_opt_pct(r.buy_pct),
        fmt_opt_pct(r.sell_pct),
        fmt_opt_pp(r.buy_pct_delta_1m_pp)
    )
    .unwrap();
    append_reason(&mut out, r.reason.as_deref());

    let rev = &d.market_context.eps_revisions;
    writeln!(out, "\nEARNINGS REVISIONS [{}]", metric_status(rev.status)).unwrap();
    writeln!(
        out,
        "  EPS estimate      {} · 30d {} · 90d {}",
        fmt_opt_usd(rev.eps_current_usd),
        fmt_opt_signed_pct(rev.rev_30d_pct),
        fmt_opt_signed_pct(rev.rev_90d_pct)
    )
    .unwrap();
    append_reason(&mut out, rev.reason.as_deref());

    if let Some(u) = &d.market_context.earnings.upcoming {
        writeln!(out, "\nUPCOMING EARNINGS").unwrap();
        writeln!(
            out,
            "  {} · EPS estimate {} · revenue estimate {}",
            fmt_timestamp(&u.date),
            fmt_opt_usd(u.eps_estimate_usd),
            fmt_opt_compact_usd(u.revenue_estimate_usd)
        )
        .unwrap();
    }
    let earnings = &d.market_context.earnings;
    if earnings.beats_count.is_some() || earnings.misses_count.is_some() {
        writeln!(
            out,
            "\nEARNINGS HISTORY · {} beats · {} misses",
            fmt_opt_usize(earnings.beats_count),
            fmt_opt_usize(earnings.misses_count)
        )
        .unwrap();
    }
    append_reason(&mut out, earnings.reason.as_deref());

    let f = &d.market_context.sec_fundamentals;
    writeln!(out, "\nSEC FUNDAMENTALS [{}]", metric_status(f.status)).unwrap();
    writeln!(
        out,
        "  Revenue / EPS     {} / {}",
        fmt_opt_compact_usd(f.latest_quarterly_revenue_usd),
        fmt_opt_usd(f.latest_quarterly_eps_diluted_usd)
    )
    .unwrap();
    writeln!(
        out,
        "  Revenue growth    {}",
        fmt_opt_signed_pct(f.yoy_revenue_growth_pct)
    )
    .unwrap();
    append_reason(&mut out, f.reason.as_deref());

    let w = &d.attention.wikipedia;
    writeln!(
        out,
        "\nCROWD ATTENTION · Wikipedia [{}]{}",
        metric_status(w.status),
        fmt_as_of(w.as_of.as_deref())
    )
    .unwrap();
    writeln!(
        out,
        "  Views / day       {} (7d avg) · {} (90d median)",
        fmt_opt_count_f64(w.avg_7d_views_per_day),
        fmt_opt_count_f64(w.median_90d_views_per_day)
    )
    .unwrap();
    writeln!(
        out,
        "  Comparison        {} · {}",
        fmt_opt_ratio(w.ratio_7d_to_90d_median),
        fmt_opt_pctl(w.percentile_90d)
    )
    .unwrap();
    append_reason(&mut out, w.reason.as_deref());

    let nv = &d.attention.news_velocity;
    writeln!(
        out,
        "\nNEWS ATTENTION [{}]{}",
        metric_status(nv.status),
        fmt_as_of(nv.as_of.as_deref())
    )
    .unwrap();
    writeln!(
        out,
        "  Last 3 days       {} clusters · {} articles · {} publishers",
        fmt_opt_usize(nv.unique_clusters_3d),
        fmt_opt_usize(nv.raw_articles_3d),
        fmt_opt_usize(nv.distinct_publishers_3d)
    )
    .unwrap();
    writeln!(
        out,
        "  Comparison        {} · {} · catalyst share {}",
        fmt_opt_ratio(nv.ratio_3d_to_90d_median),
        fmt_opt_pctl(nv.percentile_90d),
        fmt_opt_pct(nv.catalyst_share_pct)
    )
    .unwrap();
    append_reason(&mut out, nv.reason.as_deref());

    let rc = &d.attention.retail_chatter;
    writeln!(
        out,
        "\nRETAIL CHATTER [{}]{}",
        metric_status(rc.status),
        fmt_as_of(rc.as_of.as_deref())
    )
    .unwrap();
    writeln!(
        out,
        "  Rank              {} · previous {}",
        fmt_opt_i64(rc.rank),
        fmt_opt_i64(rc.rank_24h_ago)
    )
    .unwrap();
    writeln!(
        out,
        "  Mentions          {} · previous {} · {}",
        fmt_opt_i64(rc.mentions_24h),
        fmt_opt_i64(rc.mentions_24h_ago),
        fmt_opt_pctl(rc.percentile_90d)
    )
    .unwrap();
    append_reason(&mut out, rc.reason.as_deref());

    let f = &d.short_volume;
    writeln!(
        out,
        "\nFINRA SHORT-VOLUME SHARE [{}]{}",
        metric_status(f.status),
        fmt_as_of(f.as_of.as_deref())
    )
    .unwrap();
    writeln!(
        out,
        "  Not short interest; this is off-exchange short volume / total volume."
    )
    .unwrap();
    writeln!(
        out,
        "  Share             {} (10d avg) · {} (90d median) · {} (latest)",
        fmt_opt_pct(f.avg_10d_short_pct),
        fmt_opt_pct(f.median_90d_short_pct),
        fmt_opt_pct(f.latest_short_pct)
    )
    .unwrap();
    writeln!(
        out,
        "  Comparison        {} vs 10d average · {}",
        fmt_opt_pp(f.latest_vs_10d_avg_pp),
        fmt_opt_pctl(f.percentile_90d)
    )
    .unwrap();
    append_reason(&mut out, f.reason.as_deref());

    append_insider_stats(&mut out, &d.insiders);

    render_prediction_markets(&mut out, &d.prediction_markets, show_urls);
    render_filings_and_headlines(
        &mut out,
        &d.market_context.recent_filings,
        &d.untrusted_text.headlines,
        show_urls,
    );
    append_source_errors(&mut out, &d.source_errors);
    out
}

fn append_market_quote(out: &mut String, q: &MarketQuoteStats) {
    writeln!(
        out,
        "\nMARKET [{}]{}",
        metric_status(q.status),
        fmt_as_of(q.as_of.as_deref())
    )
    .unwrap();
    writeln!(out, "  Price             {}", fmt_opt_usd(q.price_usd)).unwrap();
    writeln!(
        out,
        "  Change            {} ({})",
        fmt_opt_signed_usd(q.change_usd),
        fmt_opt_signed_pct(q.change_pct)
    )
    .unwrap();
    writeln!(out, "  Previous close    {}", fmt_opt_usd(q.prev_close_usd)).unwrap();
    append_reason(out, q.reason.as_deref());
}

fn append_insider_stats(out: &mut String, ins: &InsiderStats) {
    writeln!(
        out,
        "\nINSIDERS · SEC Form 4, 90 days [{}]",
        metric_status(ins.status)
    )
    .unwrap();
    if ins.status == MetricStatus::Missing {
        writeln!(out, "  Activity           Not reported").unwrap();
        append_reason(out, ins.reason.as_deref());
        return;
    }
    writeln!(
        out,
        "  Discretionary buys {} · {} · {} insiders · {} clusters",
        ins.discretionary_buys.tx_count,
        fmt_compact_usd(ins.discretionary_buys.total_usd),
        ins.discretionary_buys.distinct_insiders,
        ins.discretionary_buys.cluster_count_14d
    )
    .unwrap();
    writeln!(
        out,
        "  10b5-1 sells       {} · {} · {} insiders",
        ins.plan_10b5_1_sells.tx_count,
        fmt_compact_usd(ins.plan_10b5_1_sells.total_usd),
        ins.plan_10b5_1_sells.distinct_insiders
    )
    .unwrap();
    writeln!(
        out,
        "  Other sells        {} · {} · {} insiders · {} clusters",
        ins.other_sells.tx_count,
        fmt_compact_usd(ins.other_sells.total_usd),
        ins.other_sells.distinct_insiders,
        ins.other_sells.cluster_count_14d
    )
    .unwrap();
    if let Some(t) = &ins.ten_pct_owner_summary {
        writeln!(
            out,
            "  10% owners         buys {} · sells {} · {} owners",
            fmt_compact_usd(t.buys_usd),
            fmt_compact_usd(t.sells_usd),
            t.distinct_owners
        )
        .unwrap();
    }
    append_reason(out, ins.reason.as_deref());
}

fn render_scan_changes(changes: &ScanChanges) -> String {
    let mut out = String::new();
    writeln!(
        out,
        "\nSINCE LAST SCAN · {}",
        fmt_timestamp(&changes.previous_scan_utc)
    )
    .unwrap();
    if changes.unchanged {
        writeln!(
            out,
            "  No recorded flags, metrics, or linked-market odds changed."
        )
        .unwrap();
        return out;
    }
    if !changes.flags_added.is_empty() {
        let flags = changes
            .flags_added
            .iter()
            .map(|flag| human_flag(flag))
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(out, "  New flags       {flags}").unwrap();
    }
    if !changes.flags_removed.is_empty() {
        let flags = changes
            .flags_removed
            .iter()
            .map(|flag| human_flag(flag))
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(out, "  Cleared flags   {flags}").unwrap();
    }
    for (metric, delta) in &changes.metric_deltas {
        writeln!(
            out,
            "  {} {}",
            human_change_metric(metric),
            fmt_metric_delta(metric, *delta)
        )
        .unwrap();
    }
    for (market, delta) in &changes.market_odds_deltas_pp {
        writeln!(out, "  {market} YES {}", fmt_opt_pp(Some(*delta))).unwrap();
    }
    out
}

fn human_change_metric(metric: &str) -> &str {
    match metric {
        "quote_price_usd" => "Price",
        "wiki_percentile_90d" => "Wikipedia 90d percentile",
        "wiki_ratio_7d_to_90d_median" => "Wikipedia 7d / 90d ratio",
        "finra_short_percentile_90d" => "FINRA short-volume 90d percentile",
        "finra_short_10d_avg_pct" => "FINRA short-volume 10d average",
        "insider_discretionary_buys_usd" => "Discretionary insider buys",
        "insider_discretionary_buyers" => "Discretionary insider buyers",
        "insider_other_sells_usd" => "Other insider sells",
        "insider_plan_10b5_1_sells_usd" => "10b5-1 insider sells",
        "analyst_buy_pct" => "Analyst buy share",
        "news_velocity_pctl_90d" => "News velocity 90d percentile",
        "pe_ttm" => "Trailing P/E",
        "fcf_yield_pct" => "FCF yield",
        "retail_chatter_rank" => "Retail chatter rank",
        _ => metric,
    }
}

fn fmt_metric_delta(metric: &str, delta: f64) -> String {
    if metric.ends_with("_usd") {
        fmt_opt_signed_usd(Some(delta))
    } else if metric.ends_with("_pct") {
        fmt_opt_pp(Some(delta))
    } else if metric.contains("percentile") || metric.contains("pctl") {
        format!("{delta:+.1} percentile points")
    } else if metric.ends_with("buyers") || metric.ends_with("rank") {
        format!("{delta:+.0}")
    } else if metric == "pe_ttm" || metric.contains("ratio") {
        format!("{delta:+.2}x")
    } else {
        format!("{delta:+.2}")
    }
}

pub(crate) fn render_scan(rows: &[WatchlistScanRow], sort_by: &str) -> String {
    if rows.is_empty() {
        return "Your watchlist is empty or has no cached rows.\n\nGet started:\n  1. cvc watch add <SYMBOL>\n  2. cvc sync <SYMBOL>\n  3. cvc scan\n".to_string();
    }
    let mut out = String::new();
    writeln!(out, "WATCHLIST SCAN").unwrap();
    writeln!(
        out,
        "{} companies · Sorted by {sort_by} · Cached data only\n",
        rows.len()
    )
    .unwrap();
    writeln!(
        out,
        "{:<8} {:>7} {:>10} {:>10} {:>10} {:>14} {:>11} {:>8}  KEY SIGNALS",
        "Symbol", "Signals", "Attention", "News", "Short", "Insider buys", "Buy ratings", "P/E"
    )
    .unwrap();
    for r in rows {
        let flags = if r.empirical_flags.is_empty() {
            MISSING.to_string()
        } else {
            r.empirical_flags
                .iter()
                .map(|f| human_flag(f))
                .collect::<Vec<_>>()
                .join("; ")
        };
        writeln!(
            out,
            "{:<8} {:>7} {:>10} {:>10} {:>10} {:>14} {:>11} {:>8}  {}",
            r.symbol,
            r.flag_count,
            fmt_wiki_pctl(r.wiki_90d_pctl, r.wiki_status),
            fmt_opt_pctl_short(r.news_vel_90d_pctl),
            fmt_opt_pctl_short(r.finra_short_90d_pctl),
            fmt_opt_compact_usd(r.insider_discretionary_buys_usd_90d),
            fmt_opt_pct(r.analyst_buy_pct),
            fmt_opt_f64(r.pe_ttm, 1),
            flags
        )
        .unwrap();
    }
    writeln!(
        out,
        "\nPercentiles compare each company with its own 90-day history."
    )
    .unwrap();
    writeln!(out, "FINRA short-volume share is not short interest.").unwrap();
    out
}

pub(crate) fn render_markets(
    query: &str,
    markets: &[PredictionMarketCandidate],
    errors: &[SourceErrorRecord],
    show_urls: bool,
) -> String {
    let mut out = String::new();
    writeln!(out, "PREDICTION MARKETS — “{query}”").unwrap();
    writeln!(out, "{} match(es)\n", markets.len()).unwrap();
    if markets.is_empty() {
        if errors.is_empty() {
            writeln!(out, "No active markets matched this search.").unwrap();
            writeln!(out, "\nHow to fix:").unwrap();
            writeln!(out, "  Try fewer words, a company name, or --venue all.").unwrap();
        } else {
            writeln!(out, "No matches were returned; the search was incomplete.").unwrap();
            writeln!(out, "\nHow to fix:").unwrap();
            writeln!(out, "  Review the source warnings below, then retry.").unwrap();
        }
    }
    for (i, m) in markets.iter().enumerate() {
        writeln!(out, "{}. {}", i + 1, m.title).unwrap();
        writeln!(
            out,
            "   Venue: {} · YES: {} · Volume: {}",
            m.venue,
            fmt_opt_probability(m.yes_prob),
            fmt_opt_compact_usd(m.volume_usd)
        )
        .unwrap();
        let mut signals = Vec::new();
        if let Some(volume) = m.signals.volume_24h {
            signals.push(format!("24h volume: {}", fmt_opt_compact_usd(Some(volume))));
        }
        if let Some(change) = m.signals.price_change_24h {
            signals.push(format!("24h move: {:+.1}pp", change * 100.0));
        }
        if let Some(spread) = m.signals.bid_ask_spread
            && spread > 0.10
        {
            signals.push(format!("wide spread: {:.1}pp", spread * 100.0));
        }
        if let Some(days) = m.signals.days_to_close {
            signals.push(format!("closes in {days}d"));
        }
        if m.sibling_count > 0 {
            signals.push(format!("+{} siblings", m.sibling_count));
        }
        if !signals.is_empty() {
            writeln!(out, "   {}", signals.join(" · ")).unwrap();
        }
        writeln!(out, "   Contract ID: {}", m.external_id).unwrap();
        if let Some(date) = &m.end_date {
            writeln!(out, "   End date: {}", fmt_timestamp(date)).unwrap();
        }
        append_url_line(&mut out, "   ", m.url.as_deref(), show_urls);
        if let Some(via) = &m.matched_query {
            writeln!(out, "   Matched via: {via}").unwrap();
        }
    }
    append_source_errors(&mut out, errors);
    if !markets.is_empty() {
        writeln!(
            out,
            "\nLink a market (venue: polymarket or kalshi; relation: bullish, bearish, or macro):"
        )
        .unwrap();
        writeln!(
            out,
            "  cvc link <SYMBOL> <VENUE> <CONTRACT_ID> \"<TITLE>\" --relation <RELATION>"
        )
        .unwrap();
    }
    out
}

pub(crate) fn render_link(
    link: &EventLinkRecord,
    snapshot: Option<&LinkedMarketStats>,
    errors: &[SourceErrorRecord],
) -> String {
    let mut out = String::new();
    writeln!(out, "Linked prediction market to {}", link.symbol).unwrap();
    writeln!(out, "\n  Market       {}", link.title).unwrap();
    writeln!(out, "  Venue        {}", link.venue).unwrap();
    writeln!(out, "  Relationship {}", human_flag(&link.relation)).unwrap();
    if let Some(snapshot) = snapshot {
        writeln!(out, "  YES          {}", fmt_opt_pct(snapshot.yes_prob_pct)).unwrap();
        writeln!(
            out,
            "  Volume       {}",
            fmt_opt_compact_usd(snapshot.volume_usd)
        )
        .unwrap();
        writeln!(
            out,
            "  Updated      {}",
            snapshot
                .as_of_utc
                .as_deref()
                .map(fmt_timestamp)
                .unwrap_or_else(|| "Not available".to_string())
        )
        .unwrap();
    } else {
        writeln!(
            out,
            "  Initial quote Not available — retry with cvc analyze {} --refresh",
            link.symbol
        )
        .unwrap();
    }
    append_source_errors(&mut out, errors);
    out
}

pub(crate) fn render_watch_added(record: &TickerRecord) -> String {
    let mut out = String::new();
    let incomplete = record.cik.is_none() || record.wiki_slug.is_none();
    if incomplete {
        writeln!(
            out,
            "{} is on your watchlist, but some company details are incomplete.",
            record.symbol
        )
        .unwrap();
    } else {
        writeln!(out, "{} is on your watchlist", record.symbol).unwrap();
    }
    writeln!(out, "\n  Company       {}", record.name).unwrap();
    writeln!(
        out,
        "  SEC company   {}",
        record.cik.as_deref().unwrap_or("Not found yet")
    )
    .unwrap();
    writeln!(
        out,
        "  Wikipedia     {}",
        record.wiki_slug.as_deref().unwrap_or("Not found yet")
    )
    .unwrap();
    writeln!(
        out,
        "  Added         {}",
        fmt_unix_timestamp(record.added_at)
    )
    .unwrap();
    if incomplete {
        writeln!(out, "\nHow to fix:").unwrap();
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

pub(crate) fn render_watch_removed(symbol: &str, removed: bool) -> String {
    if removed {
        format!("Removed {symbol} and its local history.\n")
    } else {
        format!("{symbol} is not on your watchlist; nothing was removed.\n")
    }
}

pub(crate) fn render_watchlist(list: &[TickerRecord]) -> String {
    if list.is_empty() {
        return "Your watchlist is empty.\n\nGet started:\n  1. cvc watch add <SYMBOL>\n  2. cvc sync <SYMBOL>\n  3. cvc analyze <SYMBOL>\n".to_string();
    }
    let mut out = String::new();
    writeln!(out, "WATCHLIST — {} companies\n", list.len()).unwrap();
    writeln!(
        out,
        "{:<8} {:<24} {:<14} {:<24} ADDED",
        "Symbol", "Company", "SEC company", "Wikipedia"
    )
    .unwrap();
    for t in list {
        writeln!(
            out,
            "{:<8} {:<24} {:<14} {:<24} {}",
            t.symbol,
            truncate(&t.name, 24),
            t.cik.as_deref().unwrap_or("Not found"),
            truncate(t.wiki_slug.as_deref().unwrap_or("Not linked"), 24),
            fmt_unix_timestamp(t.added_at)
        )
        .unwrap();
    }
    out
}

#[cfg(test)]
pub(crate) fn render_macro(r: &MacroRegimeReport, show_urls: bool) -> String {
    render_macro_with_options(r, show_urls, None, false)
}

pub(crate) fn render_macro_with_options(
    r: &MacroRegimeReport,
    show_urls: bool,
    section: Option<MacroSection>,
    compact: bool,
) -> String {
    let mut out = String::new();
    writeln!(out, "US MACRO DASHBOARD").unwrap();
    writeln!(out, "As of {}", fmt_timestamp(&r.as_of_utc)).unwrap();
    append_data_status(&mut out, &r.source_errors);

    // Regime & Divergence Synthesis Banner (always shown right below Data status)
    if !r.synthesis.banner_lines.is_empty()
        || !r.synthesis.extreme_flags.is_empty()
        || !r.synthesis.divergence_flags.is_empty()
    {
        writeln!(out, "\nREGIME & DIVERGENCE BANNER").unwrap();
        for line in &r.synthesis.banner_lines {
            writeln!(out, "  • {line}").unwrap();
        }
        if compact || section == Some(MacroSection::Flags) {
            if !r.synthesis.extreme_flags.is_empty() {
                writeln!(out, "\nEXTREME FLAGS (<=10th / >=90th 52w pctl)").unwrap();
                for flag in &r.synthesis.extreme_flags {
                    writeln!(out, "  - {flag}").unwrap();
                }
            }
            if !r.synthesis.divergence_flags.is_empty() {
                writeln!(out, "\nCROSS-SOURCE DIVERGENCES").unwrap();
                for flag in &r.synthesis.divergence_flags {
                    writeln!(out, "  - {flag}").unwrap();
                }
            }
        }
    }

    // Historical Diff block when --diff 7d|30d was requested
    if let Some(diff) = &r.historical_diff {
        writeln!(
            out,
            "\nHISTORICAL DIFF · trailing {} (vs. ~{})",
            diff.window, diff.target_date
        )
        .unwrap();
        if diff.fred_changes.is_empty() && diff.cot_changes.is_empty() {
            writeln!(
                out,
                "  No prior observations within lookback window to compare."
            )
            .unwrap();
        } else {
            for fc in &diff.fred_changes {
                let delta_str = match fc.unit.as_str() {
                    "%" | "pp" => format!("{} pp", fmt_signed_f64_commas(fc.delta, 2)),
                    "persons" => fmt_signed_i64(fc.delta.round() as i64),
                    "USD bn" => format!("{} bn", fmt_signed_f64_commas(fc.delta, 1)),
                    "USD tn" => format!("{} tn", fmt_signed_f64_commas(fc.delta, 2)),
                    "bps" => format!("{} bps", fmt_signed_f64_commas(fc.delta, 1)),
                    _ => fmt_signed_f64_commas(fc.delta, 2),
                };
                writeln!(
                    out,
                    "  [FRED] {:<32} {:>12}  ({} -> {})",
                    truncate(&fc.label, 32),
                    delta_str,
                    fc.prior_date,
                    fc.latest_date
                )
                .unwrap();
            }
            for cc in &diff.cot_changes {
                writeln!(
                    out,
                    "  [COT]  {:<32} {:>18} ({:+.1} pp OI; {} -> {})",
                    truncate(&cc.market_name, 32),
                    fmt_opt_signed_contracts(Some(cc.net_contracts_delta)),
                    cc.net_pct_oi_delta_pp,
                    cc.prior_date,
                    cc.latest_date
                )
                .unwrap();
            }
        }
    }

    if compact {
        append_catalysts_footer(&mut out, &r.upcoming_catalysts);
        append_source_errors(&mut out, &r.source_errors);
        return out;
    }

    let show_odds = section.is_none() || section == Some(MacroSection::Odds);
    let show_cot = section.is_none() || section == Some(MacroSection::Cot);
    let show_fred = section.is_none() || section == Some(MacroSection::Fred);
    let show_news = section.is_none() || section == Some(MacroSection::News);

    if show_odds {
        writeln!(out, "\nPREDICTION MARKETS").unwrap();
        if !r.implied_fed_path.is_empty() {
            writeln!(out, "  Implied Fed Path (normalized)").unwrap();
            for m in &r.implied_fed_path {
                writeln!(
                    out,
                    "    {}: Cut: {:.1}% | Hold: {:.1}% | Hike: {:.1}%  ({} contracts)",
                    m.meeting, m.cut_prob_pct, m.hold_prob_pct, m.hike_prob_pct, m.contract_count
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
                writeln!(out, "  {category}").unwrap();
                for m in markets {
                    writeln!(out, "    {}", m.title).unwrap();
                    if let Some(spread) = m.spread_pp {
                        writeln!(
                            out,
                            "      consensus YES {:.1}% (Δ {:.1} pp · poly {:.1}% / kalshi {:.1}%) · volume {}",
                            m.consensus_prob_pct,
                            spread,
                            m.polymarket_prob_pct.unwrap_or(0.0),
                            m.kalshi_prob_pct.unwrap_or(0.0),
                            fmt_opt_compact_usd(m.total_volume_usd)
                        )
                        .unwrap();
                    } else {
                        writeln!(
                            out,
                            "      {} · YES {:.1}% · volume {}",
                            m.venues.join("/"),
                            m.consensus_prob_pct,
                            fmt_opt_compact_usd(m.total_volume_usd)
                        )
                        .unwrap();
                    }
                    for url in &m.urls {
                        append_url_line(&mut out, "      ", Some(url.as_str()), show_urls);
                    }
                }
            }
        } else if r.polymarket_macro.is_empty() && r.kalshi_macro.is_empty() {
            writeln!(out, "  Not available — no macro markets returned.").unwrap();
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
                writeln!(out, "  {category}").unwrap();
                for m in markets {
                    writeln!(out, "    {}", m.title).unwrap();
                    writeln!(
                        out,
                        "      {} · YES {} · volume {}",
                        m.venue,
                        fmt_opt_probability(m.yes_prob),
                        fmt_opt_compact_usd(m.volume_usd)
                    )
                    .unwrap();
                    append_url_line(&mut out, "      ", m.url.as_deref(), show_urls);
                }
            }
        }
    }

    if show_cot {
        writeln!(
            out,
            "\nFUTURES POSITIONING · CFTC COT (Legacy + TFF / Disaggregated)"
        )
        .unwrap();
        if r.cftc_macro_cot.is_empty() {
            writeln!(out, "  Not available — no cached CFTC reports.").unwrap();
        } else {
            writeln!(
                out,
                "{:<8} {:<22} {:>18} {:>10} {:>18} {:>18}",
                "Code", "Market", "Net position", "% OI", "4w change", "52w percentile"
            )
            .unwrap();
            for c in &r.cftc_macro_cot {
                writeln!(
                    out,
                    "{:<8} {:<22} {:>18} {:>10} {:>18} {:>18}",
                    c.contract_code,
                    truncate(&c.market_name, 22),
                    fmt_opt_contracts(c.noncomm_net_contracts),
                    fmt_opt_signed_pct(c.noncomm_net_pct_oi),
                    fmt_opt_signed_contracts(c.noncomm_net_4w_change_contracts),
                    fmt_pctl_bar(c.percentile_52w)
                )
                .unwrap();
                if let (Some(fast_lbl), Some(slow_lbl), Some(fast_pct), Some(slow_pct)) = (
                    c.fast_money_label.as_deref(),
                    c.slow_money_label.as_deref(),
                    c.fast_money_net_pct_oi,
                    c.slow_money_net_pct_oi,
                ) {
                    let div_note = c
                        .fast_vs_slow_divergence_pp
                        .map(|d| format!(" · Δ {d:+.1} pp"))
                        .unwrap_or_default();
                    writeln!(
                        out,
                        "  Split: {fast_lbl} {fast_pct:+.1}% OI vs. {slow_lbl} {slow_pct:+.1}% OI{div_note}"
                    )
                    .unwrap();
                }
                if let Some(date) = &c.as_of {
                    writeln!(
                        out,
                        "  Report date: {} · {}",
                        fmt_timestamp(date),
                        metric_status(c.status)
                    )
                    .unwrap();
                }
                append_reason(&mut out, c.reason.as_deref());
            }
            if let Some(cg) = &r.copper_gold {
                writeln!(out, "  Copper/Gold (Growth vs. Fear): {}", cg.summary).unwrap();
            }
        }
    }

    if show_fred {
        writeln!(out, "\nMACRO INDICATORS (FRED + DERIVED)").unwrap();
        if r.fred_macro.is_empty() {
            writeln!(out, "  Not available — no FRED observations.").unwrap();
        } else {
            writeln!(
                out,
                "  {:<42} {:>11} {:>11} {:>14} {:>18}",
                "Indicator", "Latest", "As of", "4w change", "52w percentile"
            )
            .unwrap();
            let mut category = "";
            for series in &r.fred_macro {
                if series.category != category {
                    category = &series.category;
                    writeln!(out, "  {category}").unwrap();
                }
                writeln!(
                    out,
                    "  {:<42} {:>11} {:>11} {:>14} {:>18}",
                    truncate(&format!("{} ({})", series.label, series.unit), 42),
                    format_fred_latest(series),
                    series.observation_date,
                    format_fred_change(series),
                    fmt_pctl_bar(series.percentile_52w)
                )
                .unwrap();
                if series.series_id == "DERIVED_NET_LIQUIDITY"
                    && let Some(c13) = series.change_13w
                {
                    writeln!(
                        out,
                        "    13w Net Liquidity change: {} USD bn",
                        fmt_signed_f64_commas(c13, 1)
                    )
                    .unwrap();
                }
            }
        }
        if !r.yield_curve_states.is_empty() {
            writeln!(out, "  Yield Curve State (4w):").unwrap();
            for yc in &r.yield_curve_states {
                let chg = yc
                    .change_4w_pp
                    .map(|v| format!(" ({:+.2} pp 4w)", v))
                    .unwrap_or_default();
                let inv = if yc.inverted { " [INVERTED]" } else { "" };
                writeln!(
                    out,
                    "    {:<6} {:+.2}%{chg} · {}{inv}",
                    yc.curve, yc.latest_spread_pct, yc.regime_label
                )
                .unwrap();
            }
        }
        if !r.treasury_daily.is_empty() {
            writeln!(out, "\nDAILY TREASURY LIQUIDITY (FISCAL DATA)").unwrap();
            writeln!(
                out,
                "  {:<42} {:>11} {:>11} {:>14} {:>18}",
                "Indicator", "Latest", "As of", "4w change", "52w percentile"
            )
            .unwrap();
            for series in &r.treasury_daily {
                writeln!(
                    out,
                    "  {:<42} {:>11} {:>11} {:>14} {:>18}",
                    truncate(&format!("{} ({})", series.label, series.unit), 42),
                    format_fred_latest(series),
                    series.observation_date,
                    format_fred_change(series),
                    fmt_pctl_bar(series.percentile_52w)
                )
                .unwrap();
            }
        }
    }

    if show_news {
        writeln!(out, "\nMACRO HEADLINES").unwrap();
        if let Some(nv) = &r.macro_news_velocity {
            if !nv.theme_surges.is_empty() {
                let tags = nv
                    .theme_surges
                    .iter()
                    .take(4)
                    .map(|s| match s.ratio_to_30d_avg {
                        Some(ratio) => format!("{}: {ratio:.1}x 30d avg", s.theme),
                        None => format!("{}: {} stories (3d)", s.theme, s.clusters_3d),
                    })
                    .collect::<Vec<_>>()
                    .join(" · ");
                writeln!(out, "  Narrative surges: {tags}").unwrap();
            } else if let Some(reason) = &nv.reason {
                writeln!(out, "  Velocity note: {reason}").unwrap();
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
        if append_formatted_headlines(&mut out, &inputs, None, false) == 0 {
            writeln!(out, "  Not reported.").unwrap();
        }
    }

    if section != Some(MacroSection::Flags) {
        append_catalysts_footer(&mut out, &r.upcoming_catalysts);
    }
    append_source_errors(&mut out, &r.source_errors);
    if !r.optional_enhancers_inactive.is_empty() {
        writeln!(out, "\nOPTIONAL SOURCES NOT CONFIGURED").unwrap();
        for source in &r.optional_enhancers_inactive {
            writeln!(out, "  - {source}").unwrap();
        }
    }
    out
}

fn append_catalysts_footer(
    out: &mut String,
    catalysts: &[crate::stats::MacroCatalystDate],
) {
    if catalysts.is_empty() {
        return;
    }
    writeln!(out, "\nUPCOMING MACRO CATALYSTS").unwrap();
    let items: Vec<String> = catalysts
        .iter()
        .map(|c| {
            let est = if c.source == "estimated_schedule" {
                " est."
            } else {
                ""
            };
            format!("{} {} ({}d{est})", c.event, c.date, c.days_away)
        })
        .collect();
    writeln!(out, "  {}", items.join("  |  ")).unwrap();
}

pub(crate) fn render_sync(r: &SyncStatusReport) -> String {
    if r.tracked_tickers == 0 && r.synced_symbols.is_empty() {
        let mut out = String::from(
            "Your watchlist is empty; no companies were processed.\nMarket-wide snapshots were attempted.\n",
        );
        if !r.source_errors.is_empty() {
            out.push_str(
                "\nSome market-wide updates failed. Available cached values were retained.\n",
            );
            append_source_errors(&mut out, &r.source_errors);
        }
        out.push_str(
            "\nGet started:\n  1. cvc watch add <SYMBOL>\n  2. cvc sync <SYMBOL>\n  3. cvc scan\n",
        );
        return out;
    }
    let mut out = String::new();
    if r.source_errors.is_empty() {
        writeln!(out, "WATCHLIST UPDATE — COMPLETE").unwrap();
    } else {
        writeln!(out, "WATCHLIST UPDATE — COMPLETED WITH WARNINGS").unwrap();
    }
    writeln!(out, "\n  Companies processed   {}", r.synced_symbols.len()).unwrap();
    writeln!(out, "  Source warnings       {}", r.source_errors.len()).unwrap();
    writeln!(
        out,
        "  Active cache entries  {} of {}",
        r.cache_entries_active, r.cache_entries_total
    )
    .unwrap();
    if r.source_errors.is_empty() {
        writeln!(out, "\nNo source warnings were reported.").unwrap();
    } else {
        writeln!(out, "\nAvailable cached values were retained.").unwrap();
        append_source_errors(&mut out, &r.source_errors);
    }
    out
}

pub(crate) fn render_status(r: &SyncStatusReport, db_path: &Path) -> String {
    let mut out = String::new();
    let finnhub = r.active_optional_sources.contains(&"finnhub");
    let fred = r.active_optional_sources.contains(&"fred");
    writeln!(out, "LOCAL DATA").unwrap();
    writeln!(out, "  Database       {}", db_path.display()).unwrap();
    writeln!(out, "  Watchlist      {} companies", r.tracked_tickers).unwrap();
    writeln!(
        out,
        "  Cache          {} active entries, {} expired",
        r.cache_entries_active,
        r.cache_entries_total - r.cache_entries_active
    )
    .unwrap();
    writeln!(
        out,
        "\nDATA SOURCES · offline status; no source checks performed"
    )
    .unwrap();
    writeln!(out, "  SEC / Wikipedia       Available").unwrap();
    writeln!(
        out,
        "  Finnhub               {}",
        if finnhub {
            "Configured"
        } else {
            "Not configured"
        }
    )
    .unwrap();
    writeln!(
        out,
        "  FRED                  {}",
        if fred {
            "Configured"
        } else {
            "Not configured"
        }
    )
    .unwrap();
    writeln!(out, "  Seeking Alpha         Available").unwrap();
    writeln!(
        out,
        "  SEC identity          {}",
        if r.has_custom_sec_user_agent {
            "Custom contact configured"
        } else {
            "Using default contact"
        }
    )
    .unwrap();
    writeln!(
        out,
        "  Wikipedia identity    {}",
        if r.has_custom_wiki_user_agent {
            "Custom contact configured"
        } else {
            "Using default contact"
        }
    )
    .unwrap();
    if !finnhub || !fred {
        writeln!(out, "\nLIMITED DATA").unwrap();
        if !finnhub {
            writeln!(out, "  Finnhub: Quotes, valuation, analyst, earnings, and company-news sections are limited.").unwrap();
        }
        if !fred {
            writeln!(out, "  FRED: Macro rates, credit, inflation, labor, and liquidity series are unavailable.").unwrap();
        }
        writeln!(out, "\nHow to fix:").unwrap();
        if !finnhub {
            writeln!(
                out,
                "  Add FINNHUB_API_KEY to ~/.crowd-vs-cash/.env, then run cvc sync."
            )
            .unwrap();
        }
        if !fred {
            writeln!(
                out,
                "  Add FRED_API_KEY to ~/.crowd-vs-cash/.env, then run cvc macro."
            )
            .unwrap();
        }
    }
    append_source_errors(&mut out, &r.source_errors);
    out
}

fn render_prediction_markets(out: &mut String, pm: &PredictionMarketsStats, show_urls: bool) {
    writeln!(out, "\nPREDICTION MARKETS [{}]", metric_status(pm.status)).unwrap();
    if let Some(tbl) = &pm.contracts {
        for row in &tbl.rows {
            writeln!(out, "  - {}", json_str(tbl.cell(row, "title"))).unwrap();
            writeln!(
                out,
                "    {} · {} · YES {} · 7d {}",
                json_str(tbl.cell(row, "venue")),
                human_flag(json_str(tbl.cell(row, "relation"))),
                fmt_opt_pct(json_f64(tbl.cell(row, "yes_prob_pct"))),
                fmt_opt_pp(json_f64(tbl.cell(row, "delta_7d_pp")))
            )
            .unwrap();
            append_url_line(
                out,
                "    ",
                tbl.cell(row, "url").and_then(Value::as_str),
                show_urls,
            );
        }
    } else {
        writeln!(out, "  No linked market.").unwrap();
        if let Some(reason) = pm.reason.as_deref()
            && !reason.starts_with("no prediction markets linked")
        {
            append_reason(out, Some(reason));
        }
    }
}

fn render_filings_and_headlines(
    out: &mut String,
    recent_filings: &RecentFilingsStats,
    headlines: &CompactTable,
    show_urls: bool,
) {
    if let Some(tbl) = &recent_filings.items {
        writeln!(out, "\nRECENT SEC FILINGS").unwrap();
        for row in tbl.rows.iter().take(5) {
            writeln!(
                out,
                "  - {} {}",
                fmt_timestamp(json_str(tbl.cell(row, "date"))),
                human_filing_summary(json_str(tbl.cell(row, "summary")))
            )
            .unwrap();
            append_url_line(
                out,
                "    ",
                tbl.cell(row, "url").and_then(Value::as_str),
                show_urls,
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
        if append_formatted_headlines(&mut section, &inputs, Some(6), show_urls) > 0 {
            writeln!(out, "\nHEADLINES · untrusted source text").unwrap();
            out.push_str(&section);
        }
    }
}

fn append_url_line(out: &mut String, indent: &str, url: Option<&str>, show_urls: bool) {
    if !show_urls {
        return;
    }
    if let Some(url) = url.filter(|url| {
        (url.starts_with("https://") || url.starts_with("http://"))
            && url.chars().all(|c| !c.is_control() && !c.is_whitespace())
    }) {
        writeln!(out, "{indent}URL: {url}").unwrap();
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
    format!(
        "{} (Items {}): {}",
        &summary[..open],
        items,
        &summary[metadata_end + 3..]
    )
}

fn attention_signal(d: &TickerDossier) -> String {
    let w = &d.attention.wikipedia;
    if w.status == MetricStatus::Suspect {
        return format!("Suspect — {}", unavailable(w.reason.as_deref()));
    }
    match (w.percentile_90d, w.ratio_7d_to_90d_median) {
        (Some(p), _) => format!("Wikipedia views: {} of 90-day history", fmt_pctl(p)),
        (None, Some(r)) => format!("Wikipedia 7d / 90d median: {}", fmt_ratio(r)),
        _ => unavailable(w.reason.as_deref()),
    }
}

fn positioning_signal(d: &TickerDossier) -> String {
    let f = &d.short_volume;
    if f.status == MetricStatus::Suspect {
        return format!("Suspect — {}", unavailable(f.reason.as_deref()));
    }
    match (f.percentile_90d, f.avg_10d_short_pct) {
        (Some(p), _) => format!(
            "FINRA short-volume share: {} of 90-day history",
            fmt_pctl(p)
        ),
        (None, Some(v)) => format!("FINRA short-volume share: {} (10d avg)", fmt_pct(v)),
        _ => unavailable(f.reason.as_deref()),
    }
}

fn insider_signal(d: &TickerDossier) -> String {
    let i = &d.insiders;
    if i.status == MetricStatus::Suspect {
        format!("Suspect — {}", unavailable(i.reason.as_deref()))
    } else if i.status == MetricStatus::Missing {
        unavailable(i.reason.as_deref())
    } else {
        format!(
            "{} discretionary buyers · {} other sellers",
            i.discretionary_buys.distinct_insiders, i.other_sells.distinct_insiders
        )
    }
}

fn valuation_signal(d: &TickerDossier) -> String {
    let v = &d.market_context.valuation;
    if v.status == MetricStatus::Suspect {
        return format!("Suspect — {}", unavailable(v.reason.as_deref()));
    }
    match (v.pe_ttm_5y_pctl, v.pe_ttm) {
        (Some(p), _) => format!("P/E: {} of 5-year history", fmt_pctl(p)),
        (None, Some(pe)) => format!("P/E: {}", fmt_f64(pe, 1)),
        _ => unavailable(v.reason.as_deref()),
    }
}

fn append_data_status(out: &mut String, errors: &[SourceErrorRecord]) {
    if errors.is_empty() {
        writeln!(out, "Data status: READY — no source warnings").unwrap();
    } else {
        writeln!(
            out,
            "Data status: PARTIAL — {} source warning(s); available cached values retained",
            errors.len()
        )
        .unwrap();
    }
}

fn append_source_errors(out: &mut String, errors: &[SourceErrorRecord]) {
    if errors.is_empty() {
        return;
    }
    writeln!(out, "\nSOURCE WARNINGS").unwrap();
    for error in errors {
        writeln!(
            out,
            "  - {}",
            format_source_warning(&error.source, &error.message)
        )
        .unwrap();
    }
}

fn append_reason(out: &mut String, reason: Option<&str>) {
    if let Some(reason) = reason {
        writeln!(out, "  Note: {}", human_reason(reason)).unwrap();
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
        "No linked market. Use cvc search-markets, then cvc link.".to_string()
    } else {
        reason.replace('_', " ")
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

fn fmt_as_of(as_of: Option<&str>) -> String {
    as_of
        .map(|v| format!(" · {}", fmt_timestamp(v)))
        .unwrap_or_default()
}

fn json_str(value: Option<&Value>) -> &str {
    value.and_then(Value::as_str).unwrap_or(MISSING)
}

fn json_f64(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|v| v.is_finite())
}

fn truncate(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        value.to_string()
    } else {
        let mut out: String = value.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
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
        "Not available".to_string()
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

fn fmt_opt_usize(value: Option<usize>) -> String {
    value
        .map(|v| fmt_i64(v as i64))
        .unwrap_or_else(|| MISSING.to_string())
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
        "Not available".to_string()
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
        .map(|v| format!("{v:+.2} pp"))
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
        return "Not available".to_string();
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
        return "Not available".to_string();
    }
    let rounded_zero = format!("{:.decimals$}", value.abs()).chars().all(|c| c == '0' || c == '.');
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

fn fmt_opt_pctl(value: Option<f64>) -> String {
    value.map(fmt_pctl).unwrap_or_else(|| MISSING.to_string())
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

fn fmt_wiki_pctl(value: Option<f64>, status: MetricStatus) -> String {
    if value.is_some() {
        return fmt_opt_pctl_short(value);
    }
    match status {
        MetricStatus::Thin => "Limited history".to_string(),
        MetricStatus::Missing => "Not available".to_string(),
        MetricStatus::Suspect => "Check source".to_string(),
        MetricStatus::Ok => MISSING.to_string(),
    }
}

fn fmt_pctl(value: f64) -> String {
    if !value.is_finite() {
        return "Not available".to_string();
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
        "Not available".to_string()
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
        return "Not available".to_string();
    }
    let abs = value.abs();
    let (divisor, suffix) = if abs >= 1_000_000_000.0 {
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

fn fmt_opt_contracts(value: Option<f64>) -> String {
    value
        .filter(|v| v.is_finite())
        .map(|v| format!("{} contracts", fmt_i64(v.round() as i64)))
        .unwrap_or_else(|| MISSING.to_string())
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
            .format("%d %b %Y, %H:%M UTC")
            .to_string();
    }
    if let Ok(value) = NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        return value.format("%d %b %Y").to_string();
    }
    raw.to_string()
}

fn fmt_unix_timestamp(timestamp: i64) -> String {
    DateTime::<Utc>::from_timestamp(timestamp, 0)
        .map(|v| v.format("%d %b %Y, %H:%M UTC").to_string())
        .unwrap_or_else(|| "Not available".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_finance_values_and_missing_states() {
        assert_eq!(fmt_compact_usd(1_250_000.0), "$1.25M");
        assert_eq!(fmt_compact_usd(-1_250_000.0), "-$1.25M");
        assert_eq!(fmt_opt_signed_usd(Some(-2.29)), "-$2.29");
        assert_eq!(fmt_opt_probability(Some(0.62)), "62.0%");
        assert_eq!(fmt_opt_pp(Some(-2.4)), "-2.40 pp");
        assert_eq!(fmt_opt_f64(Some(f64::NAN), 2), "Not available");
        assert_eq!(fmt_opt_f64(None, 2), "Not reported");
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
            "14 Feb 2026, 15:30 UTC"
        );
        assert_eq!(fmt_timestamp("2026-02-14"), "14 Feb 2026");
        assert_eq!(
            fmt_timestamp("2026-02-14T15:30:00+02:00"),
            "14 Feb 2026, 13:30 UTC"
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
        let output = render_sync(&report);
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
        let sync = render_sync(&report);
        assert!(sync.contains("watchlist is empty"));
        assert!(sync.contains("cvc watch add <SYMBOL>"));
        assert!(!sync.contains("COMPLETE"));

        let status = render_status(&report, Path::new("test.db"));
        assert!(status.contains("offline status; no source checks performed"));
        assert!(status.contains("Finnhub               Not configured"));
        assert!(status.contains("FRED                  Not configured"));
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
        let output = render_sync(&report);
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
        append_market_quote(&mut output, &quote);
        assert!(output.contains("MARKET [OK] · 13 Feb 2026, 20:00 UTC"));

        output.clear();
        append_insider_stats(
            &mut output,
            &crate::stats::compute_insider_stats(&[], false, 0),
        );
        assert!(output.contains("Activity           Not reported"));
        assert!(output.contains("SEC CIK unresolved"));
        assert!(!output.contains("Discretionary buys 0"));
        assert!(!output.contains("10b5-1 sells       0"));
    }

    #[test]
    fn scan_distinguishes_limited_history_from_missing_data() {
        assert_eq!(fmt_wiki_pctl(None, MetricStatus::Thin), "Limited history");
        assert_eq!(fmt_wiki_pctl(None, MetricStatus::Missing), "Not available");
        assert_eq!(fmt_wiki_pctl(None, MetricStatus::Ok), "Not reported");
    }

    #[test]
    fn scan_changes_are_formatted_without_raw_metric_names() {
        let changes = ScanChanges {
            previous_scan_utc: "2026-02-14T15:30:00Z".to_string(),
            unchanged: false,
            flags_added: vec!["wiki_attention_spike".to_string()],
            flags_removed: vec![],
            metric_deltas: std::collections::BTreeMap::from([
                ("quote_price_usd".to_string(), -2.29),
                ("wiki_percentile_90d".to_string(), 5.0),
            ]),
            market_odds_deltas_pp: std::collections::BTreeMap::from([(
                "polymarket:contract".to_string(),
                2.4,
            )]),
        };
        let output = render_scan_changes(&changes);
        assert!(output.contains("SINCE LAST SCAN · 14 Feb 2026, 15:30 UTC"));
        assert!(output.contains("Wikipedia attention spike"));
        assert!(output.contains("Price -$2.29"));
        assert!(output.contains("Wikipedia 90d percentile +5.0 percentile points"));
        assert!(output.contains("polymarket:contract YES +2.40 pp"));
        assert!(!output.contains("wiki_attention_spike"));
        assert!(!output.contains("quote_price_usd"));
    }

    #[test]
    fn empty_watchlist_has_next_steps() {
        let output = render_watchlist(&[]);
        assert!(output.contains("Your watchlist is empty"));
        assert!(output.contains("cvc watch add <SYMBOL>"));
    }

    #[test]
    fn empty_market_search_distinguishes_no_matches_from_failed_sources() {
        let output = render_markets("missing", &[], &[], false);
        assert!(output.contains("No active markets matched"));
        assert!(output.contains("--venue all"));

        let errors = [SourceErrorRecord::new("polymarket", "HTTP 500")];
        let output = render_markets("missing", &[], &errors, false);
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
        let hidden = render_markets("Fed", &markets, &[], false);
        assert!(hidden.contains("24h volume: $24.00K"));
        assert!(hidden.contains("24h move: -0.3pp"));
        assert!(hidden.contains("wide spread: 20.0pp"));
        assert!(hidden.contains("closes in 25d"));
        assert!(hidden.contains("+2 siblings"));
        assert!(!hidden.contains("URL:"));

        let shown = render_markets("Fed", &markets, &[], true);
        assert!(shown.contains("   URL: https://polymarket.com/event/fed-cut\n"));
    }

    #[test]
    fn command_hints_do_not_interpolate_shell_active_provider_fields() {
        let markets = [PredictionMarketCandidate {
            venue: "polymarket".to_string(),
            external_id: "contract-1$(touch BAD)`whoami`".to_string(),
            title: "Will BTC reach $100,000? $(touch BAD) `whoami`".to_string(),
            yes_prob: Some(0.5),
            volume_usd: Some(1_000.0),
            end_date: None,
            url: None,
            matched_query: None,
            signals: Default::default(),
            sibling_count: 0,
        }];
        let output = render_markets("bitcoin", &markets, &[], false);
        let command = output
            .lines()
            .find(|line| line.trim_start().starts_with("cvc link "))
            .expect("link command hint");
        assert_eq!(
            command.trim(),
            "cvc link <SYMBOL> <VENUE> <CONTRACT_ID> \"<TITLE>\" --relation <RELATION>"
        );
        assert!(output.contains("relation: bullish, bearish, or macro"));
        assert!(!command.contains('$'));
        assert!(!command.contains('`'));
        assert!(output.contains("Contract ID: contract-1$(touch BAD)`whoami`"));
        assert!(output.contains("Will BTC reach $100,000? $(touch BAD) `whoami`"));
    }

    #[test]
    fn filing_and_headline_sections_toggle_optional_source_urls() {
        let filings = RecentFilingsStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: None,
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
        render_filings_and_headlines(&mut hidden, &filings, &headlines, false);
        assert!(hidden.contains("8-K (Items 5.02, 9.01): Officer change and exhibits"));
        assert_eq!(
            human_filing_summary("8-K [2.02]: Beat estimates"),
            "8-K (Items 2.02): Beat estimates"
        );
        assert!(!hidden.contains("primary_html"));
        assert!(!hidden.contains("URL:"));
        assert!(hidden.contains("Legacy article without a URL"));

        let mut shown = String::new();
        render_filings_and_headlines(&mut shown, &filings, &headlines, true);
        assert!(shown.contains("    URL: https://www.sec.gov/Archives/edgar/data/1/filing.htm\n"));
        assert!(shown.contains("    URL: https://example.com/article\n"));
        assert_eq!(shown.matches("    URL: https://").count(), 2);
        assert!(shown.contains("Legacy article without a URL"));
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
        render_prediction_markets(&mut output, &stats, false);
        assert!(!output.contains("URL:"));

        output.clear();
        render_prediction_markets(&mut output, &stats, true);
        assert!(output.contains("    URL: https://kalshi.com/markets/kxtest\n"));

        market.url = None;
        let stats = crate::stats::compute_prediction_markets_stats(&[market]);
        output.clear();
        render_prediction_markets(&mut output, &stats, true);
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

        let rendered = render_dossier(&dossier, false);
        assert!(rendered.contains("Crowd attention   Suspect — wrong wikipedia slug"));
        assert!(rendered.contains("Cash / insiders   Suspect — post-IPO lockup window"));
        assert!(!rendered.contains("Wikipedia 7d / 90d median: 4.20x"));
        assert!(!rendered.contains("discretionary buyers"));
    }

    #[test]
    fn macro_dashboard_formats_bars_signed_deltas_compact_and_diff() {
        use crate::stats::{
            CftcCotStats, CrossVenueMacroMarket, ImpliedFedMeetingPath, MacroCatalystDate,
            MacroHistoricalDiff, MacroRegimeSynthesis, MacroSeriesDiff,
        };

        let report = MacroRegimeReport {
            as_of_utc: "2026-12-06T12:00:00Z".into(),
            synthesis: MacroRegimeSynthesis {
                extreme_flags: vec!["COT E-MINI S&P 500: crowded long (96th 52w pctl)".into()],
                divergence_flags: vec!["Narrative vs. labor: recession fear vs benign claims".into()],
                banner_lines: vec![
                    "Extremes: COT E-MINI S&P 500 crowded long (96th pctl)".into(),
                    "Divergence: Narrative vs. labor".into(),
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
            copper_gold: None,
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
            optional_enhancers_inactive: vec![],
        };

        let full = render_macro_with_options(&report, false, None, false);
        assert!(full.contains("REGIME & DIVERGENCE BANNER"));
        assert!(full.contains("HISTORICAL DIFF · trailing 7d"));
        assert!(full.contains("Jun 2026: Cut: 65.0% | Hold: 30.0% | Hike: 5.0%"));
        assert!(full.contains("Δ 4.5 pp"));
        assert!(full.contains("+61,257 contracts"));
        assert!(full.contains("-10,000"));
        assert!(full.contains("[██████████]  96%"));
        assert!(full.contains("UPCOMING MACRO CATALYSTS"));
        assert!(full.contains("FOMC 2026-12-09"));

        let compact = render_macro_with_options(&report, false, None, true);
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
        render_filings_and_headlines(&mut dossier_out, &filings, &headlines, false);
        assert!(dossier_out.contains("  - [H01] 2026-12-06 [Yahoo] Nvidia expands sovereign AI deals\n"));
        assert!(dossier_out.contains("  - [H02] 2026-12-06 [Seeking Alpha] Nvidia: Sovereign AI Tailwinds\n"));
        assert!(dossier_out.contains("  - [H03] 2026-12-05 [Reuters] Chip supply tightens into 2027\n"));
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

        let macro_out = render_macro_with_options(&macro_report, false, Some(MacroSection::News), false);
        assert!(macro_out.contains("  - [H01] 2026-12-06 [Reuters] Federal Reserve holds benchmark rate steady\n"));
        assert!(macro_out.contains("  - [H02] 2026-12-06 [Seeking Alpha] Treasury yields climb after payrolls surprise\n"));
        assert!(!macro_out.contains("[H03]"), "duplicate macro story must be collapsed");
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
                title_or_text: "Nvidia semiconductor capex outlook stays resilient - Reuters".into(),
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
                title_or_text: "I'm 45 and tired of stock market volatility. Can I park cash in savings?".into(),
                url: Some("https://finance.yahoo.com/news/offtopic".into()),
            },
        ])
        .await
        .unwrap();

        let cfg = crate::config::AppConfig::default();
        let clients = crate::sources::SourceClients::new(&cfg).unwrap();
        let svc = crate::service::CvcService::from_parts(cfg, db, clients);
        let dossier = svc.build_ticker_dossier(&rec, false, vec![]).await.unwrap();
        assert!(dossier.narrative.sources.contains(&"seeking_alpha".to_string()));
        let rendered = render_dossier(&dossier, false);
        assert!(!rendered.contains("I'm 45 and tired"));
        assert!(rendered.contains("[H01] 2026-12-06 [Yahoo] Nvidia launches next-gen cloud platform"));
        assert!(rendered.contains("[H02] 2026-12-06 [Seeking Alpha] Nvidia: Data Center Margin Deep Dive"));
        assert!(rendered.contains("[H03] 2026-12-06 [Reuters] Nvidia semiconductor capex outlook stays resilient"));
        assert!(rendered.contains("[H04] 2026-12-06 [CNBC] NVDA AI server shipments beat consensus"));
    }
}
