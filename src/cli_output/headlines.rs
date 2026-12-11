use super::*;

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
#[must_use]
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
                    crate::sources::HEADLINE_DISPLAY_JACCARD_THRESHOLD,
                    crate::sources::HEADLINE_DISPLAY_MIN_TOKENS,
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

pub(super) fn append_formatted_headlines(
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
        let cont_avail = theme.max_width().saturating_sub(4).max(1);
        let prefix_col = 4 + visible_width(&prefix_plain) + 1;
        if prefix_col + 12 > theme.max_width() {
            let fitted_prefix = truncate_display_width(&prefix_plain, cont_avail);
            let _ = writeln!(out, "  - {}", theme.muted(&fitted_prefix));
            for line in wrap_plain_text(&h.title, cont_avail, cont_avail) {
                let _ = writeln!(out, "    {line}");
            }
        } else {
            let prefix_styled = theme.muted(&prefix_plain);
            let first_avail = theme.max_width().saturating_sub(prefix_col);
            let wrapped = wrap_plain_text(&h.title, first_avail, cont_avail);
            if let Some((first, rest)) = wrapped.split_first() {
                let _ = writeln!(out, "  - {prefix_styled} {first}");
                for line in rest {
                    let _ = writeln!(out, "    {line}");
                }
            }
        }
        append_url_line(out, "    ", h.url.as_deref(), show_urls, theme);
    }
    formatted.len()
}

pub(super) fn normalize_headline_date(raw: Option<&str>) -> String {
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

pub(super) fn clean_headline_text(raw: &str) -> String {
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

pub(super) fn extract_publisher_and_title(
    cleaned: &str,
    raw_source: Option<&str>,
) -> (String, bool, String) {
    let provider = raw_source
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && !s.eq_ignore_ascii_case("unknown")
                && !s.eq_ignore_ascii_case("not reported")
        })
        .map(canonicalize_publisher);
    let source_is_aggregator = provider.as_ref().is_none_or(|(_, is_agg)| *is_agg);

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

    let mut final_title = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !final_title.is_empty() {
            final_title.push(' ');
        }
        final_title.push_str(word);
    }
    let (publisher, is_fallback) = match (extracted, provider) {
        (Some((name, false)), _) => (name, false),
        (_, Some((name, false))) => (name, false),
        (_, Some((name, true))) => (name, true),
        (Some((name, true)), None) => (name, true),
        (None, None) => ("Unknown".to_string(), true),
    };

    (publisher, is_fallback, final_title)
}

pub(super) fn record_extracted_publisher(extracted: &mut Option<(String, bool)>, raw_tag: &str) {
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

pub(super) fn is_headline_id_tag(tag: &str) -> bool {
    let trimmed = tag.trim();
    let Some(rest) = trimmed
        .strip_prefix('H')
        .or_else(|| trimmed.strip_prefix('h'))
    else {
        return false;
    };
    !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
}

pub(super) fn matches_provider(candidate: &str, provider: Option<&(String, bool)>) -> bool {
    let Some((prov_name, _)) = provider else {
        return false;
    };
    let (cand_name, _) = canonicalize_publisher(candidate);
    cand_name.eq_ignore_ascii_case(prov_name)
}

pub(super) fn looks_like_domain(raw: &str) -> bool {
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

pub(super) fn looks_like_generic_publisher(raw: &str) -> bool {
    let mut words = raw.split_whitespace();
    let Some(first) = words.next() else {
        return false;
    };
    let count = 1 + words.count();
    if count > 6
        || !raw.chars().any(|c| c.is_ascii_alphabetic())
        || raw.ends_with(['?', '!', ';', ':'])
    {
        return false;
    }
    if count >= 4 {
        let first_lc = first.to_ascii_lowercase();
        if matches!(
            first_lc.as_str(),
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

pub(super) fn lookup_canonical_publisher(raw: &str) -> Option<(&'static str, bool)> {
    let trimmed = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '[' | ']' | '"' | '\'' | '(' | ')'));
    if trimmed.is_empty() {
        return None;
    }
    let mut spaced = String::with_capacity(trimmed.len());
    let mut compact = String::with_capacity(trimmed.len());
    let mut prev_space = true;
    for ch in trimmed.chars() {
        if ch == '_' || ch.is_whitespace() {
            if !prev_space {
                spaced.push(' ');
                prev_space = true;
            }
        } else {
            let lc = ch.to_ascii_lowercase();
            spaced.push(lc);
            if lc.is_ascii_alphanumeric() {
                compact.push(lc);
            }
            prev_space = false;
        }
    }
    if spaced.ends_with(' ') {
        spaced.pop();
    }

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

pub(super) fn is_known_publisher(raw: &str) -> bool {
    lookup_canonical_publisher(raw).is_some()
}

pub(super) fn canonicalize_publisher(raw: &str) -> (String, bool) {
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

#[cfg(test)]
mod tests {
    use super::*;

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
            data_completeness: Default::default(),
            macro_diagnostics: None,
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
            watched_at: None,
        };
        db.upsert_cached_ticker(&rec.metadata()).await.unwrap();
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
}
