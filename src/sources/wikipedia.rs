use std::fmt;

use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, SeqAccess, Visitor};

use crate::db::Db;
use crate::db::repo::WikiSpikeAuditRecord;
use crate::error::Result;
use crate::sources::{FetchSpec, HttpProfile, SourceClients, parse_source_json};

const TTL_WIKI_SECS: i64 = 24 * 3_600;
const TTL_OPENSEARCH_SECS: i64 = 7 * 86_400;
const TTL_WIKI_AUDIT_SECS: i64 = 12 * 3_600;

#[derive(Debug, Deserialize)]
struct WikiPageviewsResp {
    items: Vec<WikiPageviewItem>,
}

#[derive(Debug, Deserialize)]
struct WikiPageviewItem {
    timestamp: String,
    views: i64,
}

#[derive(Debug, Deserialize)]
struct MediaWikiQueryResp {
    query: Option<MediaWikiQueryBody>,
}

#[derive(Debug, Deserialize)]
struct MediaWikiQueryBody {
    #[serde(default)]
    pages: Vec<MediaWikiPage>,
}

#[derive(Debug, Deserialize)]
struct MediaWikiPage {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    missing: bool,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    categories: Vec<MediaWikiCategory>,
    #[serde(default)]
    revisions: Vec<MediaWikiRevision>,
}

#[derive(Debug, Deserialize)]
struct MediaWikiCategory {
    title: String,
}

#[derive(Debug, Deserialize)]
struct MediaWikiRevision {
    timestamp: Option<String>,
    comment: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
}

fn is_corporate_wiki_description(desc: &str) -> bool {
    let low = desc.to_lowercase();
    if low.contains("topics referred to by the same term") || low.contains("disambiguation") {
        return false;
    }
    const CORP_HINTS: &[&str] = &[
        "company",
        "corporation",
        "conglomerate",
        "bank",
        "manufacturer",
        "retailer",
        "airline",
        "insurer",
        "insurance",
        "financial services",
        "holding",
        "firm",
        "enterprise",
        "automaker",
        "biotechnology",
        "pharmaceutical",
        "semiconductor",
        "software",
        "telecommunications",
        "utility",
        "exchange-traded",
        "fund",
        "investment",
        "brokerage",
        "retail",
        "publisher",
        "marketplace",
        "restaurant",
        "aerospace",
        "railroad",
        "logistics",
        "hospitality",
        "streaming",
        "e-commerce",
        "department store",
        "supermarket",
        "chain",
        "brand",
        "real estate",
        "reit",
        "oil and gas",
        "mining",
        "casino",
    ];
    CORP_HINTS
        .iter()
        .any(|h| contains_phrase_word_bounded(&low, h))
}

fn contains_phrase_word_bounded(haystack: &str, needle: &str) -> bool {
    let trimmed = needle.trim();
    if trimmed.is_empty() {
        return false;
    }
    haystack.match_indices(trimmed).any(|(start, _)| {
        let end = start + trimmed.len();
        let before_ok = start == 0
            || !haystack[..start]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric);
        let after_ok = end == haystack.len()
            || !haystack[end..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric);
        before_ok && after_ok
    })
}

fn corporate_title_candidates(query: &str, extra_slug: Option<&str>) -> Vec<String> {
    let trimmed = query.trim();
    let base = trimmed.replace(' ', "_");
    let mut out: Vec<String> = Vec::new();
    let mut push_unique = |s: String| {
        if !s.is_empty() && !out.iter().any(|e| e.eq_ignore_ascii_case(&s)) {
            out.push(s);
        }
    };
    if let Some(slug) = extra_slug.map(str::trim).filter(|s| !s.is_empty()) {
        push_unique(slug.replace(' ', "_"));
    }
    if !base.is_empty() {
        let low = base.to_lowercase();
        if !low.ends_with("_inc.") && !low.ends_with("_inc") && !low.ends_with("_corporation") {
            push_unique(format!("{base}_Inc."));
            push_unique(format!("{base}_Corporation"));
            push_unique(format!("{base}_(company)"));
        }
        push_unique(base);
    }
    out
}

/// Pure parser for `MediaWiki` `action=query&redirects=1&prop=description&formatversion=2` JSON.
/// Picks the canonical non-redirect corporate article slug, ignoring non-company common-noun
/// articles (e.g., `Apple` fruit, `Alphabet` writing system) and disambiguation pages.
pub fn parse_corporate_wiki_slug_json(body: &str) -> Result<Option<String>> {
    let parsed: MediaWikiQueryResp =
        parse_source_json("wikipedia", "MediaWiki corporate slug JSON", body)?;
    let Some(pages) = parsed.query.map(|q| q.pages) else {
        return Ok(None);
    };

    let mut corporate_titles: Vec<String> = pages
        .into_iter()
        .filter(|p| !p.missing)
        .filter_map(|p| {
            let title = p.title?.trim().to_string();
            let desc = p.description.as_deref()?;
            if title.is_empty() || !is_corporate_wiki_description(desc) {
                return None;
            }
            Some(title)
        })
        .collect();

    if corporate_titles.is_empty() {
        return Ok(None);
    }

    // Prefer explicit corporate titles (`Inc.`, `Corporation`, `(company)`) when multiple
    // corporate pages exist, otherwise return the canonical redirected title (e.g., `Nvidia`).
    corporate_titles.sort_by_key(|t| {
        let low = t.to_lowercase();
        i32::from(
            !(low.ends_with(" inc.")
                || low.ends_with(" corporation")
                || low.ends_with(" (company)")),
        )
    });
    Ok(corporate_titles
        .into_iter()
        .next()
        .map(|t| t.replace(' ', "_")))
}

/// Pure check on a `MediaWiki` `action=query&redirects=1&prop=description&formatversion=2` response:
/// returns `Some(better_slug)` when `current_slug` resolves to a clearly non-corporate article
/// (such as `Apple` -> "Edible fruit" or `Alphabet` -> "Set of letters...") and a distinct
/// canonical corporate article is present among the candidates.
pub fn detect_non_corporate_slug_repair(body: &str, current_slug: &str) -> Result<Option<String>> {
    let parsed: MediaWikiQueryResp =
        parse_source_json("wikipedia", "MediaWiki slug repair JSON", body)?;
    let Some(pages) = parsed.query.map(|q| q.pages) else {
        return Ok(None);
    };

    let current_title = current_slug.trim().replace('_', " ");
    let current_is_non_corporate = pages.iter().any(|p| {
        !p.missing
            && p.title
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case(&current_title))
            && p.description
                .as_deref()
                .is_some_and(|d| !d.trim().is_empty() && !is_corporate_wiki_description(d))
    });
    if !current_is_non_corporate {
        return Ok(None);
    }

    let best = parse_corporate_wiki_slug_json(body)?;
    Ok(best.filter(|slug| !slug.eq_ignore_ascii_case(current_slug.trim())))
}

/// Probes `MediaWiki` canonical redirects and article descriptions for explicit corporate/fund
/// pages matching `query`, returning `None` when no corporate/fund article exists and propagating
/// upstream/transport errors instead of swallowing them.
pub async fn resolve_corporate_wiki_slug(
    clients: &SourceClients,
    db: &Db,
    query: &str,
) -> Result<Option<String>> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let candidates = corporate_title_candidates(trimmed, None);
    if candidates.is_empty() {
        return Ok(None);
    }
    let joined = candidates.join("|");
    let encoded_titles = urlencoding::encode(&joined);
    let probe_url = format!(
        "https://en.wikipedia.org/w/api.php?action=query&redirects=1&prop=description&titles={encoded_titles}&format=json&formatversion=2"
    );
    let probe_key = format!("wiki:corp:{}", trimmed.to_lowercase());
    let _permit = clients.wiki_sem.acquire().await.ok();
    let (slug, _) = clients
        .cached_get_profile(
            db,
            HttpProfile::Wiki,
            Some(&clients.wiki_limiter),
            FetchSpec::new(
                "wikipedia",
                &probe_key,
                &probe_url,
                TTL_OPENSEARCH_SECS,
                false,
            ),
            parse_corporate_wiki_slug_json,
        )
        .await?;
    Ok(slug)
}

/// Uses `MediaWiki` canonical redirect + description probing (with `OpenSearch` fallback) to infer a
/// canonical English Wikipedia article slug for a confirmed company/topic without landing on common nouns.
pub async fn resolve_wiki_slug(
    clients: &SourceClients,
    db: &Db,
    query: &str,
) -> Result<Option<String>> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }

    // Step 1: single-call canonical redirect + description probe for corporate variants
    if let Ok(Some(slug)) = resolve_corporate_wiki_slug(clients, db, trimmed).await {
        return Ok(Some(slug));
    }

    // Step 2: OpenSearch fallback, preferring explicit corporate-titled hits over bare nouns
    let encoded = urlencoding::encode(trimmed);
    let url = format!(
        "https://en.wikipedia.org/w/api.php?action=opensearch&search={encoded}&limit=5&namespace=0&format=json"
    );
    let cache_key = format!("wiki:opensearch:{}", trimmed.to_lowercase());

    let _permit = clients.wiki_sem.acquire().await.ok();
    let (opensearch, _) = clients
        .cached_get_profile(
            db,
            HttpProfile::Wiki,
            Some(&clients.wiki_limiter),
            FetchSpec::new("wikipedia", &cache_key, &url, TTL_OPENSEARCH_SECS, false),
            |body| parse_source_json::<OpenSearchResp>("wikipedia", "opensearch JSON", body),
        )
        .await?;

    if !opensearch.urls.is_empty() {
        let slugs: Vec<String> = opensearch
            .urls
            .iter()
            .filter_map(|u| {
                let raw_slug = u.rsplit("/wiki/").next()?;
                if raw_slug.is_empty() || raw_slug == u {
                    return None;
                }
                Some(
                    urlencoding::decode(raw_slug)
                        .map_or_else(|_| raw_slug.to_string(), std::borrow::Cow::into_owned),
                )
            })
            .collect();
        if let Some(corp) = slugs.iter().find(|s| {
            let l = s.to_lowercase();
            l.ends_with("_inc.")
                || l.ends_with("_corporation")
                || l.ends_with("_(company)")
                || l.ends_with("_company")
        }) {
            return Ok(Some(corp.clone()));
        }
        if let Some(first) = slugs.into_iter().next() {
            return Ok(Some(first));
        }
    }

    if let Some(title) = opensearch.titles.first() {
        return Ok(Some(title.replace(' ', "_")));
    }

    Ok(None)
}

#[derive(Default)]
struct OpenSearchResp {
    titles: Vec<String>,
    urls: Vec<String>,
}

impl<'de> Deserialize<'de> for OpenSearchResp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct ArrVisitor;
        impl<'de> Visitor<'de> for ArrVisitor {
            type Value = OpenSearchResp;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("opensearch JSON array")
            }

            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<OpenSearchResp, A::Error> {
                let mut out = OpenSearchResp::default();
                let mut idx = 0usize;
                loop {
                    let next = match idx {
                        1 => seq.next_element::<Option<Vec<String>>>()?.map(|v| {
                            out.titles = v.unwrap_or_default();
                        }),
                        3 => seq.next_element::<Option<Vec<String>>>()?.map(|v| {
                            out.urls = v.unwrap_or_default();
                        }),
                        _ => seq.next_element::<IgnoredAny>()?.map(|_| ()),
                    };
                    if next.is_none() {
                        break;
                    }
                    idx += 1;
                }
                Ok(out)
            }
        }
        deserializer.deserialize_seq(ArrVisitor)
    }
}

/// Checks whether a cached single-word/ambiguous Wikipedia slug actually points to a non-company
/// article (e.g., `Apple` fruit or `Alphabet` writing system) and returns the canonical corporate
/// article slug (`Apple_Inc.`, `Alphabet_Inc.`) when one exists.
pub async fn repair_non_company_wiki_slug(
    clients: &SourceClients,
    db: &Db,
    current_slug: &str,
    company_name: &str,
) -> Result<Option<String>> {
    let cur = current_slug.trim();
    let name = company_name.trim();
    if cur.is_empty() || name.is_empty() {
        return Ok(None);
    }
    let cur_low = cur.to_lowercase();
    if cur_low.ends_with("_inc.")
        || cur_low.ends_with("_corporation")
        || cur_low.ends_with("_(company)")
        || cur_low.ends_with("_company")
    {
        return Ok(None);
    }

    let candidates = corporate_title_candidates(name, Some(cur));
    if candidates.len() < 2 {
        return Ok(None);
    }
    let joined = candidates.join("|");
    let encoded_titles = urlencoding::encode(&joined);
    let url = format!(
        "https://en.wikipedia.org/w/api.php?action=query&redirects=1&prop=description&titles={encoded_titles}&format=json&formatversion=2"
    );
    let cache_key = format!("wiki:repair:{}:{}", cur_low, name.to_lowercase());

    let _permit = clients.wiki_sem.acquire().await.ok();
    let (repair, _) = clients
        .cached_get_profile(
            db,
            HttpProfile::Wiki,
            Some(&clients.wiki_limiter),
            FetchSpec::new("wikipedia", &cache_key, &url, TTL_OPENSEARCH_SECS, false),
            |body| detect_non_corporate_slug_repair(body, cur),
        )
        .await?;
    Ok(repair)
}

/// Fetches 95 days of daily English Wikipedia user pageviews for `wiki_slug`.
pub async fn fetch_wiki_pageviews(
    clients: &SourceClients,
    db: &Db,
    wiki_slug: &str,
    force_refresh: bool,
) -> Result<Vec<(String, i64)>> {
    let now = Utc::now();
    let end = (now - Duration::days(1)).format("%Y%m%d").to_string();
    let start = (now - Duration::days(96)).format("%Y%m%d").to_string();

    let canonical_slug = urlencoding::decode(wiki_slug.trim()).map_or_else(
        |_| wiki_slug.trim().to_string(),
        std::borrow::Cow::into_owned,
    );
    let encoded_slug = urlencoding::encode(&canonical_slug);
    let url = format!(
        "https://wikimedia.org/api/rest_v1/metrics/pageviews/per-article/en.wikipedia/all-access/user/{encoded_slug}/daily/{start}/{end}"
    );
    let cache_key = format!("wiki:pv:{canonical_slug}:{start}:{end}");

    let _permit = clients.wiki_sem.acquire().await.ok();
    let (points, _) = clients
        .cached_get_profile(
            db,
            HttpProfile::Wiki,
            Some(&clients.wiki_limiter),
            FetchSpec::new("wikipedia", &cache_key, &url, TTL_WIKI_SECS, force_refresh),
            parse_wiki_pageviews_json,
        )
        .await?;

    Ok(points)
}

/// Conditional single-call `MediaWiki` audit (`prop=categories|revisions`) invoked when Wikipedia
/// pageviews spike, detecting obituary/biography pages, media/disambiguation pages, and cultural edits.
pub async fn fetch_wiki_spike_audit(
    clients: &SourceClients,
    db: &Db,
    symbol: &str,
    wiki_slug: &str,
    force_refresh: bool,
) -> Result<WikiSpikeAuditRecord> {
    let canonical_slug = urlencoding::decode(wiki_slug.trim()).map_or_else(
        |_| wiki_slug.trim().to_string(),
        std::borrow::Cow::into_owned,
    );
    let encoded = urlencoding::encode(&canonical_slug);
    let url = format!(
        "https://en.wikipedia.org/w/api.php?action=query&titles={encoded}&redirects=1&prop=categories|revisions&cllimit=max&rvprop=timestamp|user|comment|tags&rvlimit=50&format=json&formatversion=2"
    );
    let cache_key = format!("wiki:audit:{canonical_slug}");

    let _permit = clients.wiki_sem.acquire().await.ok();
    let now_ts = Utc::now().timestamp();
    let (audit, _) = clients
        .cached_get_profile(
            db,
            HttpProfile::Wiki,
            Some(&clients.wiki_limiter),
            FetchSpec::new(
                "wikipedia",
                &cache_key,
                &url,
                TTL_WIKI_AUDIT_SECS,
                force_refresh,
            ),
            |body| parse_wiki_spike_audit_json(body, symbol, &canonical_slug, now_ts),
        )
        .await?;

    Ok(audit)
}

/// Pure parser for `MediaWiki` `prop=categories|revisions` (`formatversion=2`) JSON.
pub fn parse_wiki_spike_audit_json(
    body: &str,
    symbol: &str,
    slug: &str,
    now_ts: i64,
) -> Result<WikiSpikeAuditRecord> {
    let parsed: MediaWikiQueryResp = parse_source_json("wikipedia", "MediaWiki audit JSON", body)?;

    let mut is_obituary_or_bio = false;
    let mut has_non_company_cat = false;
    let mut has_corporate_cat = false;
    let mut has_cultural_edits = false;
    let mut has_financial_edits = false;
    let mut edits_7d = 0i64;
    let mut notes: Vec<&'static str> = Vec::new();

    let cutoff_7d = now_ts - 7 * 86_400;

    if let Some(page) = parsed.query.and_then(|q| q.pages.into_iter().next()) {
        for cat in &page.categories {
            let low = cat.title.to_lowercase();
            if low.contains("deaths in ")
                || low.ends_with(" deaths")
                || low.contains("burials")
                || low.contains("living people")
                || low.contains("deceased")
            {
                is_obituary_or_bio = true;
            }
            if low.contains("disambiguation pages")
                || low.contains(" films")
                || low.contains("video games")
                || low.contains(" songs")
                || low.contains("television series")
            {
                has_non_company_cat = true;
            }
            if low.contains("companies")
                || low.contains("exchange-traded")
                || low.contains("stock market")
                || low.contains("corporations")
                || low.contains("banks")
                || low.contains("financial services")
                || low.contains("retailers")
                || low.contains("manufacturers")
                || low.contains("brands")
                || (low.contains("market ind") && !low.contains("set index"))
            {
                has_corporate_cat = true;
            }
        }

        for rev in &page.revisions {
            // Skip reverted vandalism
            let reverted = rev.tags.iter().any(|t| {
                t.eq_ignore_ascii_case("mw-reverted") || t.eq_ignore_ascii_case("mw-rollback")
            });
            if reverted {
                continue;
            }
            let ts = rev
                .timestamp
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map_or(0, |dt| dt.timestamp());
            if ts < cutoff_7d {
                continue;
            }
            edits_7d += 1;

            let comment = rev.comment.as_deref().unwrap_or("").to_lowercase();
            if comment.is_empty() {
                continue;
            }
            if contains_any(
                &comment,
                &[
                    "died",
                    "death",
                    "passing",
                    "passed away",
                    "obituary",
                    "obit",
                    "funeral",
                    "rip ",
                ],
            ) {
                is_obituary_or_bio = true;
            }
            if contains_any(
                &comment,
                &[
                    "did you know",
                    "main page",
                    "on this day",
                    "box office",
                    "episode",
                    "season ",
                    "album",
                    "super bowl",
                    "outage",
                    "anniversary",
                ],
            ) {
                has_cultural_edits = true;
            }
            if contains_any(
                &comment,
                &[
                    "earnings",
                    "acquisition",
                    "merger",
                    "ipo",
                    "layoff",
                    "bankruptcy",
                    "sec ",
                    "antitrust",
                    "settlement",
                    "stock",
                    "revenue",
                    "quarterly",
                    "ceo",
                    "cfo",
                    "buyout",
                ],
            ) {
                has_financial_edits = true;
            }
        }
    }

    let is_non_company_page = has_non_company_cat && !has_corporate_cat;
    if is_obituary_or_bio {
        notes.push("obituary/biography category or edits");
    }
    if is_non_company_page {
        notes.push("non-company media/disambiguation page");
    }
    if has_cultural_edits {
        notes.push("cultural/main-page/outage edits");
    }
    if has_financial_edits {
        notes.push("corporate/financial edits");
    }

    Ok(WikiSpikeAuditRecord {
        symbol: symbol.to_uppercase(),
        slug: slug.to_string(),
        is_obituary_or_bio,
        is_non_company_page,
        has_cultural_edits,
        has_financial_edits,
        edits_7d,
        detail: if notes.is_empty() {
            None
        } else {
            Some(notes.join("; "))
        },
        updated_at: now_ts,
    })
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles
        .iter()
        .any(|n| contains_phrase_word_bounded(haystack, n))
}

/// Pure parser for Wikimedia REST v1 daily pageviews response.
pub fn parse_wiki_pageviews_json(body: &str) -> Result<Vec<(String, i64)>> {
    let parsed: WikiPageviewsResp = parse_source_json("wikipedia", "pageviews JSON", body)?;

    let mut by_date: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
    for item in parsed.items {
        if item.views < 0 || !item.timestamp.is_ascii() || item.timestamp.len() < 8 {
            continue;
        }
        if let Ok(d) = chrono::NaiveDate::parse_from_str(&item.timestamp[0..8], "%Y%m%d") {
            by_date.insert(d.format("%Y-%m-%d").to_string(), item.views);
        }
    }
    Ok(by_date.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_wiki_pageviews_skips_non_ascii_timestamps_without_panicking() {
        let body = r#"{"items":[{"timestamp":"2026年01月01","views":10},{"timestamp":"2026010200","views":42}]}"#;
        let parsed = parse_wiki_pageviews_json(body).unwrap();
        assert_eq!(parsed, vec![("2026-01-02".to_string(), 42)]);
    }
}
