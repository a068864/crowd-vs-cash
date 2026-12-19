use std::collections::{BTreeMap, BTreeSet};

use crate::cli_format::{truncate_prose_safe, truncate_words};

pub const HEADLINE_DISPLAY_JACCARD_THRESHOLD: f64 = 0.85;
pub const HEADLINE_DISPLAY_MIN_TOKENS: usize = 3;

#[must_use]
pub fn decode_html_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        if let Some((entity_len, ch)) = match_html_entity(after) {
            out.push(ch);
            rest = &after[entity_len..];
        } else {
            out.push('&');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
}

pub(crate) fn match_html_entity(s: &str) -> Option<(usize, char)> {
    const ENTITIES: &[(&str, char)] = &[
        ("&amp;", '&'),
        ("&quot;", '"'),
        ("&apos;", '\''),
        ("&nbsp;", ' '),
        ("&#160;", ' '),
        ("&#x27;", '\''),
        ("&#39;", '\''),
        ("&#8217;", '\''),
        ("&#8216;", '\''),
        ("&#8220;", '"'),
        ("&#8221;", '"'),
        ("&#8211;", '-'),
        ("&#8212;", '-'),
        ("&mdash;", '-'),
        ("&ndash;", '-'),
        ("&#x2F;", '/'),
        ("&#47;", '/'),
        ("&lt;", '<'),
        ("&gt;", '>'),
    ];
    for &(pat, ch) in ENTITIES {
        if s.starts_with(pat) {
            return Some((pat.len(), ch));
        }
    }
    if let Some(after_hash) = s.strip_prefix("&#")
        && let Some(semi) = after_hash.find(';')
        && (1..=8).contains(&semi)
    {
        let body = &after_hash[..semi];
        let code = if let Some(hex) = body.strip_prefix('x').or_else(|| body.strip_prefix('X')) {
            u32::from_str_radix(hex, 16).ok()
        } else {
            body.parse::<u32>().ok()
        };
        if let Some(cp) = code
            && let Some(ch) = decode_numeric_entity_char(cp)
        {
            return Some((2 + semi + 1, ch));
        }
    }
    None
}

fn decode_numeric_entity_char(cp: u32) -> Option<char> {
    let ch = match cp {
        0x00A0 | 0x2000..=0x200B | 0x202F | 0x205F | 0x3000 => ' ',
        0x2013 | 0x2014 => '-',
        0x2018 | 0x2019 => '\'',
        0x201C | 0x201D => '"',
        0x2022 | 0x25AA | 0x25CF => ' ',
        0..=0x1F | 0x7F..=0x9F => return None,
        _ => char::from_u32(cp)?,
    };
    Some(ch)
}

#[must_use]
pub fn strip_html_tags(raw: &str) -> String {
    if !raw.contains('<') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len().min(64_000));
    let mut rest = raw;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let after_lt = &rest[start + 1..];
        let looks_like_tag = after_lt
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_alphabetic() || matches!(b, b'/' | b'!' | b'?'));
        if looks_like_tag && let Some(end) = after_lt.find('>') {
            out.push(' ');
            rest = &after_lt[end + 1..];
        } else {
            out.push('<');
            rest = after_lt;
        }
    }
    out.push_str(rest);
    out
}

pub(crate) fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

pub(crate) fn scrub_terminal_controls(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if is_bidi_control(c) {
            continue;
        } else if c.is_control() {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out
}

fn clean_plain_text(raw: &str) -> String {
    let stage1 = strip_html_tags(raw);
    let stage2 = if stage1.contains('&') {
        let decoded = decode_html_entities(&stage1);
        if decoded.contains('<') {
            strip_html_tags(&decoded)
        } else {
            decoded
        }
    } else {
        stage1
    };
    let stage2 = scrub_terminal_controls(&stage2);

    // Strip raw URLs and collapse whitespace without per-token lowercase allocation.
    let mut cleaned = String::with_capacity(stage2.len().min(512));
    for tok in stage2.split_whitespace() {
        let trimmed = tok.trim_matches(|c: char| {
            matches!(
                c,
                '(' | ')' | '[' | ']' | '"' | '\'' | '<' | '>' | ',' | '.'
            )
        });
        let is_url = trimmed
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
            || trimmed
                .get(..8)
                .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
            || trimmed
                .get(..4)
                .is_some_and(|p| p.eq_ignore_ascii_case("www."));
        if !is_url {
            if !cleaned.is_empty() {
                cleaned.push(' ');
            }
            cleaned.push_str(tok);
        }
    }
    cleaned
}

#[must_use]
pub fn clean_snippet(raw: &str, max_chars: usize) -> String {
    truncate_words(&clean_plain_text(raw), max_chars)
}

#[must_use]
pub fn clean_prose_excerpt(raw: &str, max_chars: usize) -> String {
    truncate_prose_safe(&clean_plain_text(raw), max_chars)
}

#[must_use]
pub fn clean_prose_excerpt_checked(raw: &str, max_chars: usize) -> (String, bool) {
    let cleaned = clean_plain_text(raw);
    let truncated = cleaned.chars().count() > max_chars;
    (truncate_prose_safe(&cleaned, max_chars), truncated)
}

/// Strips `[Publisher] `, trailing ` - Publisher`, and optional wire prefixes,
/// returning normalized text and token set for deduplication/clustering.
#[must_use]
pub fn normalize_headline_tokens(
    text: &str,
    sym_low: Option<&str>,
    company_tokens: Option<&BTreeSet<String>>,
    strip_stopwords: bool,
) -> (String, BTreeSet<String>) {
    let s = strip_headline_chrome(text);

    let unified = s
        .replace(['\u{2018}', '\u{2019}'], "'")
        .replace(['\u{201c}', '\u{201d}'], "\"")
        .replace(['\u{2013}', '\u{2014}'], " ");

    const STOP: &[&str] = &[
        "the", "a", "an", "to", "of", "in", "on", "for", "with", "at", "by", "from", "as", "is",
        "are", "was", "be", "says", "said", "report", "reports", "stock", "shares", "inc", "corp",
        "ltd", "plc", "co",
    ];

    let tokens: Vec<String> = unified
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty() && (!strip_stopwords || !STOP.contains(t)))
        .map(|t| match (sym_low, company_tokens) {
            (Some(sym), Some(ct)) if !sym.is_empty() && ct.contains(t) => sym.to_string(),
            _ => t.to_string(),
        })
        .collect();
    let norm = tokens.join(" ");
    let set: BTreeSet<String> = tokens.into_iter().collect();
    (norm, set)
}

#[must_use]
pub fn token_overlap(a: &BTreeSet<String>, b: &BTreeSet<String>) -> (f64, f64) {
    let min_len = a.len().min(b.len());
    if min_len == 0 {
        return (0.0, 0.0);
    }
    let inter = a.intersection(b).count();
    let union = a.union(b).count();
    let jaccard = if union == 0 {
        0.0
    } else {
        inter as f64 / union as f64
    };
    let containment = inter as f64 / min_len as f64;
    (jaccard, containment)
}

/// Shared normalized-headline duplicate check used by narrative output and story clustering.
#[must_use]
pub fn is_duplicate_headline(
    previous_norm: &str,
    previous_tokens: &BTreeSet<String>,
    candidate_norm: &str,
    candidate_tokens: &BTreeSet<String>,
    jaccard_threshold: f64,
    min_tokens: usize,
    containment_threshold: Option<f64>,
) -> bool {
    if previous_norm == candidate_norm {
        return true;
    }
    if previous_tokens.len().min(candidate_tokens.len()) < min_tokens {
        return false;
    }
    let (jaccard, containment) = token_overlap(previous_tokens, candidate_tokens);
    jaccard >= jaccard_threshold
        || containment_threshold.is_some_and(|threshold| containment >= threshold)
}

/// Default token-set Jaccard similarity threshold for collapsing syndicated wire headlines.
pub const MACRO_HEADLINE_JACCARD_THRESHOLD: f64 = 0.85;

/// Ranks headline outlet priority so primary wire services are preferred over local syndicates.
fn wire_source_priority(headline: &str) -> u8 {
    let low = headline.to_ascii_lowercase();
    let suffix = [" - ", " | ", " — ", " – "]
        .iter()
        .find_map(|sep| low.rfind(sep).map(|idx| &low[idx + sep.len()..]))
        .unwrap_or(low.as_str());
    const PRIMARY_WIRES: &[&str] = &[
        "reuters",
        "associated press",
        "ap news",
        "bloomberg",
        "wall street journal",
        "wsj",
        "financial times",
        "cnbc",
        "federal reserve",
        "bureau of labor statistics",
        "bea",
    ];
    u8::from(!PRIMARY_WIRES.iter().any(|wire| suffix.contains(wire)))
}

/// Collapses syndicated/duplicate headlines using normalized title equality or token-set
/// Jaccard similarity >= `jaccard_threshold`, keeping the primary/earliest source for each
/// story cluster and returning retained items sorted newest-first.
pub fn deduplicate_headlines<T, FTitle, FTs>(
    items: Vec<T>,
    get_title: FTitle,
    get_ts: FTs,
    jaccard_threshold: f64,
) -> Vec<T>
where
    FTitle: Fn(&T) -> &str,
    FTs: Fn(&T) -> i64,
{
    struct Cluster<T> {
        norm: String,
        tokens: BTreeSet<String>,
        best: T,
        best_priority: u8,
        best_ts: i64,
        latest_ts: i64,
    }

    let mut clusters: Vec<Cluster<T>> = Vec::new();
    for item in items {
        let title = get_title(&item);
        let ts = get_ts(&item);
        let prio = wire_source_priority(title);
        let (norm, tokens) = normalize_headline_tokens(title, None, None, true);
        if norm.is_empty() {
            continue;
        }
        let matched = clusters.iter_mut().find(|c| {
            is_duplicate_headline(
                &c.norm,
                &c.tokens,
                &norm,
                &tokens,
                jaccard_threshold,
                3,
                None,
            )
        });
        if let Some(cluster) = matched {
            if ts > cluster.latest_ts {
                cluster.latest_ts = ts;
            }
            // Keep primary wire source first; tie-break by earliest publication timestamp.
            if (prio, ts) < (cluster.best_priority, cluster.best_ts) {
                cluster.best = item;
                cluster.best_priority = prio;
                cluster.best_ts = ts;
            }
        } else {
            clusters.push(Cluster {
                norm,
                tokens,
                best: item,
                best_priority: prio,
                best_ts: ts,
                latest_ts: ts,
            });
        }
    }

    clusters.sort_by(|a, b| {
        b.latest_ts
            .cmp(&a.latest_ts)
            .then_with(|| a.best_ts.cmp(&b.best_ts))
    });
    clusters.into_iter().map(|c| c.best).collect()
}

/// Convenience wrapper for deduplicating `TextEvidenceRecord` macro headlines.
#[must_use]
pub fn deduplicate_macro_headlines(
    items: Vec<crate::db::repo::TextEvidenceRecord>,
) -> Vec<crate::db::repo::TextEvidenceRecord> {
    deduplicate_headlines(
        items,
        |r| r.title_or_text.as_str(),
        |r| r.published_at,
        MACRO_HEADLINE_JACCARD_THRESHOLD,
    )
}

/// Deterministically extracts up to `max_queries` recurring catalyst phrases or named entities
/// from recent headlines for a ticker (requiring ≥2 distinct headlines per phrase) to expand
/// Polymarket/Kalshi prediction-market searches beyond bare ticker/company matches.
#[expect(
    clippy::too_many_lines,
    reason = "legacy catalyst phrase extractor predating complexity ratchet"
)]
pub fn extract_news_catalyst_queries(
    headlines: &[&str],
    symbol: &str,
    company_name: &str,
    max_queries: usize,
) -> Vec<String> {
    if headlines.len() < 2 || max_queries == 0 {
        return Vec::new();
    }

    let sym_low = symbol.trim().to_lowercase();
    let company_tokens: BTreeSet<String> = company_name
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 2)
        .map(String::from)
        .collect();

    // (required_words, canonical_query, priority_bonus)
    const PAIR_CATALYSTS: &[(&str, &str, &str, usize)] = &[
        ("china", "tariff", "China tariffs", 16),
        ("china", "tariffs", "China tariffs", 16),
        ("export", "control", "export controls", 16),
        ("export", "controls", "export controls", 16),
        ("export", "ban", "export controls", 15),
        ("chip", "ban", "export controls", 15),
        ("doj", "antitrust", "DOJ antitrust", 16),
        ("antitrust", "lawsuit", "DOJ antitrust", 15),
        ("antitrust", "case", "DOJ antitrust", 15),
        ("antitrust", "probe", "DOJ antitrust", 15),
        ("federal", "reserve", "Fed rate", 13),
        ("fed", "rate", "Fed rate", 13),
        ("rate", "cut", "Fed rate cut", 14),
        ("rate", "cuts", "Fed rate cut", 14),
        ("rate", "hike", "Fed rate", 13),
        ("interest", "rates", "Fed rate", 12),
        ("trade", "war", "trade war", 14),
        ("government", "shutdown", "government shutdown", 14),
        ("debt", "ceiling", "debt ceiling", 14),
        ("fda", "approval", "FDA approval", 14),
        ("clinical", "trial", "FDA approval", 12),
        ("board", "member", "board resignation", 13),
        ("ceo", "resignation", "CEO resignation", 14),
        ("ceo", "resigns", "CEO resignation", 14),
        ("stock", "split", "stock split", 11),
    ];

    const SINGLE_CATALYSTS: &[(&str, &str, usize)] = &[
        ("tariffs", "tariffs", 9),
        ("tariff", "tariffs", 9),
        ("antitrust", "antitrust", 9),
        ("recession", "recession", 9),
        ("inflation", "inflation", 8),
        ("sanctions", "sanctions", 9),
        ("bankruptcy", "bankruptcy", 10),
        ("robotaxi", "robotaxi", 11),
        ("taiwan", "Taiwan", 10),
        ("openai", "OpenAI", 11),
        ("anthropic", "Anthropic", 11),
        ("bitcoin", "Bitcoin", 9),
        ("opec", "OPEC", 9),
        ("tiktok", "TikTok", 11),
        ("acquires", "acquisition", 8),
        ("acquisition", "acquisition", 8),
        ("merger", "merger", 8),
        ("buyout", "buyout", 9),
    ];

    const ENTITY_STOP: &[&str] = &[
        "the",
        "a",
        "an",
        "to",
        "of",
        "in",
        "on",
        "for",
        "with",
        "at",
        "by",
        "from",
        "as",
        "is",
        "are",
        "was",
        "be",
        "why",
        "how",
        "what",
        "when",
        "where",
        "who",
        "will",
        "can",
        "could",
        "should",
        "would",
        "may",
        "might",
        "this",
        "that",
        "these",
        "those",
        "here",
        "there",
        "top",
        "best",
        "new",
        "big",
        "high",
        "low",
        "more",
        "most",
        "after",
        "before",
        "amid",
        "over",
        "under",
        "into",
        "out",
        "about",
        "against",
        "between",
        "stock",
        "stocks",
        "share",
        "shares",
        "market",
        "markets",
        "wall",
        "street",
        "analyst",
        "analysts",
        "investor",
        "investors",
        "trader",
        "traders",
        "quarter",
        "quarterly",
        "earnings",
        "revenue",
        "profit",
        "price",
        "target",
        "targets",
        "rating",
        "ratings",
        "buy",
        "sell",
        "hold",
        "bull",
        "bear",
        "growth",
        "value",
        "fund",
        "funds",
        "etf",
        "index",
        "dow",
        "jones",
        "nasdaq",
        "nyse",
        "sec",
        "inc",
        "corp",
        "corporation",
        "company",
        "companies",
        "group",
        "holdings",
        "capital",
        "partners",
        "bank",
        "financial",
        "finance",
        "research",
        "news",
        "report",
        "reports",
        "update",
        "alert",
        "breaking",
        "exclusive",
        "analysis",
        "opinion",
        "today",
        "week",
        "month",
        "year",
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
        "january",
        "february",
        "march",
        "april",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
        "reuters",
        "bloomberg",
        "cnbc",
        "wsj",
        "forbes",
        "barron",
        "barrons",
        "yahoo",
        "google",
        "seeking",
        "alpha",
        "motley",
        "fool",
        "benzinga",
        "tipranks",
        "zacks",
        "barchart",
        "marketwatch",
        "investorplace",
        "associated",
        "press",
        "business",
        "wire",
        "globenewswire",
        "newswire",
        "ceo",
        "cfo",
        "cto",
        "coo",
        "chief",
        "executive",
        "officer",
        "data",
        "center",
        "artificial",
        "intelligence",
        "tech",
        "technology",
        "semiconductor",
        "semiconductors",
        "chip",
        "chips",
        "global",
        "united",
        "states",
        "american",
        "first",
        "second",
        "third",
        "fourth",
        "record",
        "million",
        "billion",
        "trillion",
    ];

    let overlaps_subject = |phrase: &str| -> bool {
        let words: Vec<String> = phrase
            .to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(String::from)
            .collect();
        if words.is_empty() {
            return true;
        }
        words
            .iter()
            .any(|w| (!sym_low.is_empty() && w == &sym_low) || company_tokens.contains(w))
    };

    // key -> (distinct_headline_count, bonus, canonical_display)
    let mut counts: BTreeMap<String, (usize, usize, String)> = BTreeMap::new();

    for raw in headlines {
        let stripped = strip_headline_chrome(raw);
        if stripped.is_empty() {
            continue;
        }

        let lower_words: BTreeSet<String> = stripped
            .to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(String::from)
            .collect();

        let mut seen_in_headline: BTreeSet<String> = BTreeSet::new();

        // Signal A1: high-signal catalyst word pairs
        for &(w1, w2, label, bonus) in PAIR_CATALYSTS {
            if lower_words.contains(w1) && lower_words.contains(w2) && !overlaps_subject(label) {
                let key = label.to_lowercase();
                if seen_in_headline.insert(key.clone()) {
                    let entry = counts
                        .entry(key)
                        .or_insert_with(|| (0, bonus, label.to_string()));
                    entry.0 += 1;
                    entry.1 = entry.1.max(bonus);
                }
            }
        }

        // Signal A2: high-signal single catalyst terms
        for &(word, label, bonus) in SINGLE_CATALYSTS {
            if lower_words.contains(word) && !overlaps_subject(label) {
                let key = label.to_lowercase();
                if seen_in_headline.insert(key.clone()) {
                    let entry = counts
                        .entry(key)
                        .or_insert_with(|| (0, bonus, label.to_string()));
                    entry.0 += 1;
                    entry.1 = entry.1.max(bonus);
                }
            }
        }

        // Signal B: recurring Title-Case / ALL-CAPS 2-word named entities (e.g., "Jensen Huang")
        let raw_tokens: Vec<&str> = stripped.split_whitespace().collect();
        for win in raw_tokens.windows(2) {
            let t1 = clean_entity_token(win[0]);
            let t2 = clean_entity_token(win[1]);
            if !is_named_entity_token(t1) || !is_named_entity_token(t2) {
                continue;
            }
            // Don't cross sentence/clause boundaries
            if win[0].ends_with(['.', ',', ':', ';', '!', '?', ')']) {
                continue;
            }
            let l1 = t1.to_lowercase();
            let l2 = t2.to_lowercase();
            if ENTITY_STOP.contains(&l1.as_str()) || ENTITY_STOP.contains(&l2.as_str()) {
                continue;
            }
            let phrase = format!("{t1} {t2}");
            if overlaps_subject(&phrase) {
                continue;
            }
            let key = format!("{l1} {l2}");
            if seen_in_headline.insert(key.clone()) {
                let entry = counts.entry(key).or_insert_with(|| (0, 4, phrase));
                entry.0 += 1;
            }
        }
    }

    let mut ranked: Vec<(usize, usize, String)> = counts
        .into_values()
        .filter(|(cnt, _, _)| *cnt >= 2)
        .map(|(cnt, bonus, label)| (cnt * 10 + bonus, cnt, label))
        .collect();

    ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
    });

    let mut selected: Vec<String> = Vec::new();
    for (_, _, label) in ranked {
        let low = label.to_lowercase();
        let redundant = selected.iter().any(|kept| {
            let k = kept.to_lowercase();
            k == low || k.contains(&low) || low.contains(&k)
        });
        if redundant {
            continue;
        }
        selected.push(label);
        if selected.len() >= max_queries {
            break;
        }
    }
    selected
}

fn strip_headline_chrome(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if s.starts_with('[')
        && let Some(end) = s.find("] ")
    {
        s = s[end + 2..].trim().to_string();
    }
    for sep in [" - ", " | ", " — ", " – "] {
        if let Some(idx) = s.rfind(sep) {
            let suffix = &s[idx + sep.len()..];
            if !suffix.is_empty() && suffix.len() <= 45 && !suffix.contains('?') {
                s.truncate(idx);
                break;
            }
        }
    }
    let wire_prefixes = [
        "update 1-",
        "update 2-",
        "update 3-",
        "update:",
        "brief-",
        "brief:",
        "corrected-",
        "rpt-",
        "exclusive:",
        "analysis:",
        "explainer:",
        "breaking:",
        "alert:",
        "press release:",
    ];
    let low_s = s.to_ascii_lowercase();
    for p in wire_prefixes {
        if low_s.starts_with(p) {
            s = s[p.len()..].trim().to_string();
            break;
        }
    }
    s
}

fn clean_entity_token(tok: &str) -> &str {
    let trimmed = tok.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    trimmed
        .strip_suffix("'s")
        .or_else(|| trimmed.strip_suffix("\u{2019}s"))
        .unwrap_or(trimmed)
}

fn is_named_entity_token(tok: &str) -> bool {
    if tok.len() < 3 || tok.len() > 24 {
        return false;
    }
    let mut chars = tok.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_uppercase() {
        return false;
    }
    tok.chars()
        .all(|c| c.is_ascii_alphabetic() || c == '-' || c == '\'')
}

/// Relevance guard ensuring a prediction market title genuinely matches the query
/// (prevents short-ticker false positives like `"SPY"` -> `"spy"` or `"ANT"` -> `"giant"`).
pub fn candidate_matches_query(title: &str, query: &str, is_ticker: bool) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return false;
    }
    if is_ticker {
        let sym = q.to_uppercase();
        if sym.len() <= 3 {
            // Require explicit uppercase ticker token (`(SPY)`, `$SPY`, or standalone `SPY`)
            return title
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '.')
                .any(|tok| tok == sym);
        }
        let sym_low = sym.to_lowercase();
        return title
            .to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '.')
            .any(|tok| tok == sym_low);
    }

    const Q_STOP: &[&str] = &[
        "the", "and", "for", "with", "inc", "corp", "ltd", "plc", "will",
    ];
    let q_words: Vec<String> = q
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 3 && !Q_STOP.contains(t))
        .map(String::from)
        .collect();

    let effective_q: Vec<String> = if q_words.is_empty() {
        q.to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(String::from)
            .collect()
    } else {
        q_words
    };
    if effective_q.is_empty() {
        return false;
    }

    let title_words: BTreeSet<String> = title
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(String::from)
        .collect();

    let matches_word = |qw: &str| -> bool {
        if title_words.contains(qw) {
            return true;
        }
        // Simple singular/plural tolerance ("tariff" <-> "tariffs", "cut" <-> "cuts")
        if let Some(stem) = qw.strip_suffix('s')
            && stem.len() >= 3
            && title_words.contains(stem)
        {
            return true;
        }
        title_words.contains(&format!("{qw}s"))
    };

    let hits = effective_q.iter().filter(|w| matches_word(w)).count();
    let required = if effective_q.len() <= 2 {
        effective_q.len()
    } else {
        2
    };
    hits >= required
}

/// Canonicalizes a news article URL for cross-feed deduplication by lowercasing the host/path,
/// dropping `www.`, fragments, trailing slashes, and common tracking query parameters.
#[must_use]
pub fn canonicalize_news_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let no_frag = trimmed.split('#').next().unwrap_or(trimmed);
    let (base, query) = match no_frag.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (no_frag, None),
    };
    let clean_base = base
        .trim_end_matches('/')
        .replace("://www.", "://")
        .to_lowercase();
    if let Some(q) = query {
        let kept: Vec<&str> = q
            .split('&')
            .filter(|kv| {
                let k = kv.split('=').next().unwrap_or("").to_lowercase();
                !k.starts_with("utm_")
                    && !matches!(k.as_str(), "yptr" | "guccounter" | "ncid" | "cmpid" | "ref")
            })
            .collect();
        if kept.is_empty() {
            Some(clean_base)
        } else {
            Some(format!("{clean_base}?{}", kept.join("&")))
        }
    } else {
        Some(clean_base)
    }
}

/// Checks whether a news headline actually references the target ticker symbol, distinctive
/// company-name tokens, or well-known parent-to-brand aliases. Strips publisher prefixes/suffixes
/// first so outlet names cannot produce false positives, and requires exact uppercase matches for
/// short (<=3 char) or common-English-word ticker symbols.
#[expect(
    clippy::too_many_lines,
    reason = "legacy ticker headline matcher predating complexity ratchet"
)]
pub fn headline_matches_ticker(headline: &str, symbol: &str, company_name: Option<&str>) -> bool {
    let stripped = strip_headline_chrome(headline);
    if stripped.is_empty() {
        return false;
    }

    let raw_tokens: Vec<&str> = stripped
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '.')
        .filter(|t| !t.is_empty())
        .collect();
    if raw_tokens.is_empty() {
        return false;
    }

    let sym_upper = symbol.trim().to_uppercase();
    if !sym_upper.is_empty() {
        const COMMON_WORD_TICKERS: &[&str] = &[
            "ALL", "ARE", "BEST", "BIG", "BILL", "CASH", "COIN", "COST", "DASH", "DECK", "FAST",
            "FIVE", "GOLD", "GOOD", "HOPE", "KEYS", "KIND", "LIFE", "LOVE", "MIND", "NEXT", "NOW",
            "OPEN", "PATH", "PLAY", "POOL", "RACE", "REAL", "SAFE", "SAVE", "SHOP", "SITE", "SNOW",
            "SPOT", "TEAM", "TECH", "TIME", "TREE", "TRIP", "TRUE", "VIEW", "WELL", "WING", "WISH",
            "WORK",
        ];
        let require_exact_upper =
            sym_upper.len() <= 3 || COMMON_WORD_TICKERS.contains(&sym_upper.as_str());

        let mut sym_variants = vec![sym_upper.clone()];
        if sym_upper.contains('-') {
            sym_variants.push(sym_upper.replace('-', "."));
        } else if sym_upper.contains('.') {
            sym_variants.push(sym_upper.replace('.', "-"));
        }
        if sym_upper == "GOOG" {
            sym_variants.push("GOOGL".to_string());
        } else if sym_upper == "GOOGL" {
            sym_variants.push("GOOG".to_string());
        }

        let ticker_hit = raw_tokens.iter().any(|tok| {
            sym_variants.iter().any(|variant| {
                if require_exact_upper {
                    *tok == variant.as_str()
                } else {
                    tok.eq_ignore_ascii_case(variant)
                }
            })
        });
        if ticker_hit {
            return true;
        }
    }

    let lower_words: Vec<String> = stripped
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(String::from)
        .collect();
    let lower_word_set: BTreeSet<&str> = lower_words.iter().map(String::as_str).collect();

    // Major holding-company -> flagship consumer/news brand aliases
    let brand_aliases: &[&str] = match sym_upper.as_str() {
        "GOOG" | "GOOGL" => &["google", "youtube", "waymo"],
        "META" => &["facebook", "instagram", "whatsapp"],
        "AMZN" => &["amazon", "aws"],
        "BRK-A" | "BRK-B" | "BRK.A" | "BRK.B" => &["berkshire", "hathaway"],
        "DIS" => &["disney"],
        "JPM" => &["jpmorgan", "chase"],
        "GS" => &["goldman"],
        _ => &[],
    };
    if brand_aliases
        .iter()
        .any(|alias| lower_word_set.contains(alias))
    {
        return true;
    }

    let Some(name) = company_name.map(str::trim).filter(|n| !n.is_empty()) else {
        return false;
    };

    const GENERIC_COMPANY_TOKENS: &[&str] = &[
        "the",
        "and",
        "for",
        "of",
        "inc",
        "corp",
        "corporation",
        "incorporated",
        "ltd",
        "limited",
        "plc",
        "llc",
        "pbc",
        "co",
        "company",
        "holdings",
        "holding",
        "group",
        "com",
        "technologies",
        "technology",
        "systems",
        "solutions",
        "platforms",
        "international",
        "global",
        "financial",
        "services",
        "capital",
        "partners",
        "communications",
        "industries",
        "enterprises",
        "american",
        "united",
        "national",
        "general",
        "first",
        "new",
        "standard",
        "resources",
        "energy",
        "health",
        "healthcare",
        "therapeutics",
        "biosciences",
        "pharmaceuticals",
        "semiconductor",
        "semiconductors",
        "electronics",
        "networks",
        "software",
        "digital",
        "media",
        "entertainment",
        "retail",
        "brands",
        "foods",
        "motors",
        "airlines",
        "air",
        "lines",
        "trust",
        "bank",
        "bancorp",
        "insurance",
        "properties",
        "realty",
        "management",
        "ventures",
        "labs",
        "studio",
        "studios",
        "interactive",
        "automotive",
        "aerospace",
        "defense",
        "logistics",
        "transport",
        "transportation",
    ];

    let all_name_tokens: Vec<String> = name
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 2)
        .map(String::from)
        .collect();
    let distinctive_tokens: Vec<&str> = all_name_tokens
        .iter()
        .map(String::as_str)
        .filter(|t| t.len() >= 3 && !GENERIC_COMPANY_TOKENS.contains(t))
        .collect();

    if !distinctive_tokens.is_empty() {
        return distinctive_tokens
            .iter()
            .any(|tok| lower_word_set.contains(tok));
    }

    // All company tokens were generic (e.g. "General Motors", "United Airlines", "Capital One"):
    // require the full normalized multi-word phrase to match contiguously.
    const LEGAL_ONLY: &[&str] = &[
        "inc",
        "corp",
        "corporation",
        "incorporated",
        "ltd",
        "limited",
        "plc",
        "llc",
        "pbc",
        "co",
        "company",
        "holdings",
        "com",
    ];
    let phrase_tokens: Vec<&str> = all_name_tokens
        .iter()
        .map(String::as_str)
        .filter(|t| !LEGAL_ONLY.contains(t))
        .collect();
    if phrase_tokens.len() >= 2 {
        return lower_words.windows(phrase_tokens.len()).any(|win| {
            win.iter()
                .map(String::as_str)
                .eq(phrase_tokens.iter().copied())
        });
    }

    false
}
