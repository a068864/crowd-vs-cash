use std::fmt::Write as _;

use crate::service::{DegradedSource, FilingTextDiffSummary, TickerDossier};
use crate::stats::{RedlineKind, SignalTone, TriageBucket};

pub(super) use super::headlines::append_formatted_headlines;
pub use super::headlines::{
    FormattedHeadline, HeadlineInput, format_headlines, format_headlines_from,
};

const BRIEFING_CSS: &str = r#"
:root {
  --bg: #fafaf8;
  --card: #ffffff;
  --ink: #1a1c1e;
  --muted: #5a6370;
  --border: #dfe3e8;
  --accent: #0f4c81;
  --danger: #b42318;
  --danger-bg: #fef3f2;
  --warn: #b54708;
  --warn-bg: #fffaeb;
  --pos: #067647;
  --pos-bg: #ecfdf3;
}
* { box-sizing: border-box; }
body {
  margin: 0 auto;
  max-width: 960px;
  padding: 24px 18px 48px;
  background: var(--bg);
  color: var(--ink);
  font: 15px/1.55 -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
}
header { border-bottom: 2px solid var(--ink); padding-bottom: 12px; margin-bottom: 20px; }
h1 { margin: 0 0 4px; font-size: 1.55rem; letter-spacing: -0.01em; }
h2 { margin: 26px 0 10px; font-size: 1.15rem; border-bottom: 1px solid var(--border); padding-bottom: 4px; }
h3 { margin: 0 0 6px; font-size: 1.05rem; }
.meta { color: var(--muted); font-size: 0.9rem; }
.triage-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(280px, 1fr)); gap: 14px; margin-bottom: 24px; }
.triage-box { background: var(--card); border: 1px solid var(--border); border-radius: 8px; padding: 12px 14px; }
.triage-list { margin: 6px 0 0; padding-left: 18px; }
.card {
  background: var(--card);
  border: 1px solid var(--border);
  border-radius: 8px;
  padding: 16px;
  margin-bottom: 16px;
}
.card-head { display: flex; flex-wrap: wrap; justify-content: space-between; align-items: baseline; gap: 8px; margin-bottom: 8px; }
.badge { display: inline-block; font-size: 0.78rem; padding: 2px 8px; border-radius: 999px; font-weight: 600; border: 1px solid var(--border); }
.badge-action { color: var(--warn); background: var(--warn-bg); border-color: #fedf89; }
.badge-quiet { color: var(--pos); background: var(--pos-bg); border-color: #abefc6; }
ul.flags { margin: 8px 0 12px; padding-left: 20px; }
li.flag-danger strong { color: var(--danger); }
li.flag-warning strong { color: var(--warn); }
li.flag-positive strong { color: var(--pos); }
.redline {
  border-left: 3px solid var(--accent);
  background: #f8fafc;
  padding: 10px 12px;
  margin-top: 10px;
  border-radius: 0 6px 6px 0;
}
.redline-title { font-weight: 600; font-size: 0.92rem; margin-bottom: 4px; }
.redline-body { font-family: ui-serif, Georgia, Cambria, serif; font-size: 0.95rem; }
del { background: var(--danger-bg); color: var(--danger); text-decoration: line-through; padding: 0 2px; border-radius: 2px; }
ins { background: var(--pos-bg); color: var(--pos); text-decoration: underline; padding: 0 2px; border-radius: 2px; }
.degraded { background: var(--warn-bg); border: 1px solid #fedf89; border-radius: 6px; padding: 8px 10px; font-size: 0.88rem; margin-top: 10px; }
a { color: var(--accent); text-decoration: none; }
a:hover { text-decoration: underline; }
@media print {
  body { background: #fff; max-width: none; padding: 0; font-size: 11pt; }
  .card, .triage-box { break-inside: avoid; page-break-inside: avoid; }
}
"#;

#[must_use]
pub fn render_watchlist_briefing_html(dossiers: &[TickerDossier]) -> String {
    let (action, quiet) = partition_triage(dossiers);
    let mut out = String::with_capacity(4096);
    out.push_str("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n");
    out.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    out.push_str("<title>Crowd vs. Cash — Watchlist Redline Briefing</title>\n<style>");
    out.push_str(BRIEFING_CSS);
    out.push_str(
        "</style>\n</head>\n<body>\n<header>\n<h1>Crowd vs. Cash — Watchlist Briefing</h1>\n",
    );
    let _ = writeln!(
        out,
        "<div class=\"meta\">Factual signal &amp; filing-redline digest · {} tracked · generated from cached SEC, FRED &amp; crowd state</div>",
        dossiers.len()
    );
    out.push_str("</header>\n");

    out.push_str("<section class=\"triage-grid\">\n");
    append_triage_html_box(
        &mut out,
        &format!("Action / Review Required ({})", action.len()),
        &action,
        true,
    );
    append_triage_html_box(
        &mut out,
        &format!("Quiet — Thesis Intact ({})", quiet.len()),
        &quiet,
        false,
    );
    out.push_str("</section>\n");

    if dossiers.is_empty() {
        out.push_str("<p class=\"meta\">No tracked tickers on the watchlist.</p>\n");
    } else {
        let _ = writeln!(out, "<h2>Action / Review Required ({})</h2>", action.len());
        if action.is_empty() {
            out.push_str("<p class=\"meta\">No active warnings or material filing redlines this cycle.</p>\n");
        } else {
            for d in &action {
                append_dossier_html_card(&mut out, d);
            }
        }

        let _ = writeln!(out, "<h2>Quiet — Thesis Intact ({})</h2>", quiet.len());
        if quiet.is_empty() {
            out.push_str("<p class=\"meta\">All tracked names require review above.</p>\n");
        } else {
            for d in &quiet {
                append_dossier_html_card(&mut out, d);
            }
        }
    }

    out.push_str("</body>\n</html>\n");
    out
}

#[must_use]
pub fn render_watchlist_briefing_markdown(dossiers: &[TickerDossier]) -> String {
    let (action, quiet) = partition_triage(dossiers);
    let mut out = String::with_capacity(2048);
    out.push_str("# Crowd vs. Cash — Watchlist Briefing\n\n");
    let _ = writeln!(out, "## Action / Review Required ({})", action.len());
    if action.is_empty() {
        out.push_str("- None.\n");
    } else {
        for d in &action {
            let _ = writeln!(
                out,
                "- **{}** ({}) — {} flag(s)",
                d.symbol,
                d.name,
                d.empirical_flags.len()
            );
        }
    }
    let _ = writeln!(out, "\n## Quiet — Thesis Intact ({})", quiet.len());
    if quiet.is_empty() {
        out.push_str("- None.\n");
    } else {
        for d in &quiet {
            let _ = writeln!(out, "- **{}** ({})", d.symbol, d.name);
        }
    }

    for d in dossiers {
        append_dossier_markdown(&mut out, d);
    }
    out
}

fn partition_triage(dossiers: &[TickerDossier]) -> (Vec<&TickerDossier>, Vec<&TickerDossier>) {
    let mut action = Vec::new();
    let mut quiet = Vec::new();
    for d in dossiers {
        match d.triage_bucket {
            TriageBucket::ActionReviewRequired => action.push(d),
            TriageBucket::QuietThesisIntact => quiet.push(d),
        }
    }
    (action, quiet)
}

fn append_triage_html_box(
    out: &mut String,
    heading: &str,
    items: &[&TickerDossier],
    is_action: bool,
) {
    out.push_str("<div class=\"triage-box\">\n");
    let _ = writeln!(out, "<h3>{}</h3>", escape_html(heading));
    if items.is_empty() {
        out.push_str("<p class=\"meta\">None</p>\n");
    } else {
        out.push_str("<ul class=\"triage-list\">\n");
        for d in items {
            let slug = anchor_id(&d.symbol);
            let badge = if is_action {
                format!(" ({} flag(s))", d.empirical_flags.len())
            } else {
                String::new()
            };
            let _ = writeln!(
                out,
                "<li><a href=\"#{slug}\"><strong>{}</strong></a> — {}{}</li>",
                escape_html(&d.symbol),
                escape_html(&d.name),
                escape_html(&badge)
            );
        }
        out.push_str("</ul>\n");
    }
    out.push_str("</div>\n");
}

fn append_dossier_html_card(out: &mut String, d: &TickerDossier) {
    let slug = anchor_id(&d.symbol);
    let badge = match d.triage_bucket {
        TriageBucket::ActionReviewRequired => {
            "<span class=\"badge badge-action\">Review Required</span>"
        }
        TriageBucket::QuietThesisIntact => "<span class=\"badge badge-quiet\">Thesis Intact</span>",
    };
    let proof_url = ticker_sec_proof_url(d);
    let _ = writeln!(out, "<article class=\"card\" id=\"{slug}\">");
    out.push_str("<div class=\"card-head\">");
    let _ = writeln!(
        out,
        "<h3>{} — {}</h3><div>{badge}</div>",
        escape_html(&d.symbol),
        escape_html(&d.name)
    );
    out.push_str("</div>\n");

    let mut meta = format!("As of {}", escape_html(&d.as_of_utc));
    if let Some(cik) = d.cik.as_deref() {
        let _ = write!(meta, " · CIK {}", escape_html(cik));
    }
    if let Some(ref url) = proof_url {
        let _ = write!(
            meta,
            " · <a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">SEC Archives</a>",
            escape_html(url)
        );
    }
    let _ = writeln!(out, "<div class=\"meta\">{meta}</div>");

    if d.empirical_flags.is_empty() {
        out.push_str("<p class=\"meta\">No active empirical risk or dislocation flags.</p>\n");
    } else {
        out.push_str("<ul class=\"flags\">\n");
        for &flag in &d.empirical_flags {
            let desc = flag.descriptor();
            let cls = tone_css_class(desc.tone);
            let label = escape_html(desc.label);
            let explanation = escape_html(desc.plain_english);
            let proof_link = proof_url
                .as_deref()
                .map(|u| {
                    format!(
                        " <a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">[SEC proof]</a>",
                        escape_html(u)
                    )
                })
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "<li data-flag=\"{}\" class=\"{cls}\"><strong>{label}</strong>: {explanation}{proof_link}</li>",
                escape_html(flag.as_str())
            );
        }
        out.push_str("</ul>\n");
    }

    for diff in d
        .fundamental_context
        .filing_text_diffs
        .iter()
        .filter(|diff| diff.is_material)
    {
        append_redline_html(out, diff);
    }

    if !d.degraded_sources.is_empty() {
        append_degraded_html(out, &d.degraded_sources);
    }
    out.push_str("</article>\n");
}

fn append_redline_html(out: &mut String, diff: &FilingTextDiffSummary) {
    out.push_str("<div class=\"redline\">\n<div class=\"redline-title\">");
    let _ = write!(
        out,
        "{} · {} ({}) · +{} / -{} paragraphs",
        escape_html(&diff.form),
        escape_html(&diff.item_code),
        escape_html(&diff.filing_date),
        diff.added_paragraphs,
        diff.removed_paragraphs
    );
    if let Some(kw) = diff.risk_keywords.as_deref() {
        let _ = write!(out, " · Keywords: {}", escape_html(kw));
    }
    if let Some(url) = diff.edgar_url.as_deref().and_then(validated_sec_url) {
        let _ = write!(
            out,
            " · <a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">Open Filing</a>",
            escape_html(url)
        );
    }
    out.push_str("</div>\n<div class=\"redline-body\">");
    if diff.redline_tokens.is_empty() {
        if let Some(ex) = diff.excerpt.as_deref() {
            let _ = write!(out, "<ins>{}</ins>", escape_html(ex));
        }
    } else {
        for (i, tok) in diff.redline_tokens.iter().enumerate() {
            if i > 0 {
                out.push(' ');
            }
            let text = escape_html(&tok.text);
            match tok.kind {
                RedlineKind::Unchanged => out.push_str(&text),
                RedlineKind::Removed => {
                    let _ = write!(out, "<del>{text}</del>");
                }
                RedlineKind::Added => {
                    let _ = write!(out, "<ins>{text}</ins>");
                }
            }
        }
    }
    if diff.redline_truncated {
        out.push_str("<span class=\"muted\"> … [truncated]</span>");
    }
    out.push_str("</div>\n</div>\n");
}

fn append_degraded_html(out: &mut String, degraded: &[DegradedSource]) {
    out.push_str("<div class=\"degraded\"><strong>Degraded upstream feeds:</strong> ");
    for (idx, ds) in degraded.iter().enumerate() {
        if idx > 0 {
            out.push_str("; ");
        }
        let last_good = ds.last_good_sync_utc.as_deref().unwrap_or("never");
        let _ = write!(
            out,
            "{} ({}, last clean: {})",
            escape_html(&ds.source_name),
            escape_html(ds.failure_kind.as_str()),
            escape_html(last_good)
        );
    }
    out.push_str("</div>\n");
}

fn append_dossier_markdown(out: &mut String, d: &TickerDossier) {
    let bucket_label = match d.triage_bucket {
        TriageBucket::ActionReviewRequired => "Review Required",
        TriageBucket::QuietThesisIntact => "Thesis Intact",
    };
    let _ = writeln!(out, "\n---\n### {} — {} [{bucket_label}]", d.symbol, d.name);
    let proof_url = ticker_sec_proof_url(d);
    if let Some(ref u) = proof_url {
        let _ = writeln!(out, "SEC Archives: {u}");
    }
    if !d.empirical_flags.is_empty() {
        out.push_str("\n**Flags:**\n");
        for &flag in &d.empirical_flags {
            let desc = flag.descriptor();
            let code = flag.as_str();
            let label = desc.label;
            if let Some(ref u) = proof_url {
                let _ = writeln!(
                    out,
                    "- **{label}** (`{code}`): {} ([SEC proof]({u}))",
                    desc.plain_english
                );
            } else {
                let _ = writeln!(out, "- **{label}** (`{code}`): {}", desc.plain_english);
            }
        }
    }
    for diff in d
        .fundamental_context
        .filing_text_diffs
        .iter()
        .filter(|diff| diff.is_material)
    {
        let _ = write!(
            out,
            "\n> **{} {} ({})** (+{}/-{} paragraphs)",
            diff.form,
            diff.item_code,
            diff.filing_date,
            diff.added_paragraphs,
            diff.removed_paragraphs
        );
        if let Some(url) = diff.edgar_url.as_deref().and_then(validated_sec_url) {
            let _ = write!(out, " — [Filing]({url})");
        }
        if !diff.redline_tokens.is_empty() {
            out.push_str("\n> ");
            for (i, tok) in diff.redline_tokens.iter().enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                match tok.kind {
                    RedlineKind::Unchanged => out.push_str(&tok.text),
                    RedlineKind::Removed => {
                        let _ = write!(out, "~~{}~~", tok.text);
                    }
                    RedlineKind::Added => {
                        let _ = write!(out, "**+{}**", tok.text);
                    }
                }
            }
            if diff.redline_truncated {
                out.push_str(" … *(truncated)*");
            }
            out.push('\n');
        } else if let Some(ex) = diff
            .excerpt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let _ = writeln!(out, "\n> {ex}");
        } else {
            out.push('\n');
        }
    }
    if !d.degraded_sources.is_empty() {
        out.push_str("\n*Degraded sources:* ");
        for (idx, ds) in d.degraded_sources.iter().enumerate() {
            if idx > 0 {
                out.push_str("; ");
            }
            let last_good = ds.last_good_sync_utc.as_deref().unwrap_or("never");
            let _ = write!(
                out,
                "{} ({}, last clean: {})",
                ds.source_name,
                ds.failure_kind.as_str(),
                last_good
            );
        }
        out.push('\n');
    }
}

fn ticker_sec_proof_url(d: &TickerDossier) -> Option<String> {
    if let Some(url) = d
        .fundamental_context
        .filing_text_diffs
        .iter()
        .find_map(|diff| diff.edgar_url.as_deref().and_then(validated_sec_url))
    {
        return Some(url.to_string());
    }
    if let Some(tbl) = &d.market_context.recent_filings.items {
        for filing in tbl.iter_filings() {
            if let Some(url) = filing.url.and_then(validated_sec_url) {
                return Some(url.to_string());
            }
        }
    }
    d.cik
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(|cik| format!("https://www.sec.gov/cgi-bin/browse-edgar?action=getcompany&CIK={cik}"))
}

fn validated_sec_url(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.starts_with("https://www.sec.gov/")
        && trimmed
            .chars()
            .all(|c| !c.is_control() && !c.is_whitespace())
    {
        Some(trimmed)
    } else {
        None
    }
}

fn tone_css_class(tone: SignalTone) -> &'static str {
    match tone {
        SignalTone::Danger => "flag-danger",
        SignalTone::Warning => "flag-warning",
        SignalTone::Positive => "flag-positive",
        SignalTone::Muted | SignalTone::Plain | SignalTone::Symbol => "flag-plain",
    }
}

fn anchor_id(symbol: &str) -> String {
    let cleaned: String = symbol
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    format!("ticker-{}", cleaned.to_ascii_lowercase())
}

fn escape_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;
    use crate::db::Db;
    use crate::db::repo::TickerMetadata;
    use crate::service::{CvcService, SourceFailureKind};
    use crate::sources::SourceClients;
    use crate::stats::RedlineToken;

    async fn base_dossier(symbol: &str, name: &str) -> TickerDossier {
        let db = Db::open_in_memory().await.unwrap();
        let rec = db
            .watch_ticker(
                &TickerMetadata {
                    symbol: symbol.into(),
                    name: name.into(),
                    cik: Some("0000320193".into()),
                    wiki_slug: None,
                    added_at: 1_796_000_000,
                },
                "2026-12-01T00:00:00Z",
            )
            .await
            .unwrap();
        let cfg = AppConfig::default();
        let clients = SourceClients::new(&cfg).unwrap();
        let svc = CvcService::from_parts(cfg, db, clients);
        svc.build_ticker_dossier(&rec, false, vec![]).await.unwrap()
    }

    #[tokio::test]
    async fn briefing_renders_zero_js_triage_redlines_and_escaped_html() {
        use crate::stats::EmpiricalFlag;
        let mut action_d = base_dossier("ACME", "Acme <Script> Corp").await;
        action_d.triage_bucket = TriageBucket::ActionReviewRequired;
        action_d.empirical_flags = vec![
            EmpiricalFlag::BuybackMirage,
            EmpiricalFlag::RefinancingCliff,
        ];
        action_d.degraded_sources = vec![DegradedSource {
            source_name: "apewisdom".into(),
            last_good_sync_utc: Some("2026-12-08T00:00:00Z".into()),
            failure_kind: SourceFailureKind::UpstreamHttpError,
        }];
        action_d.fundamental_context.filing_text_diffs = vec![FilingTextDiffSummary {
            form: "10-K".into(),
            period_key: "FY2026".into(),
            item_code: "risk_factors".into(),
            filing_date: "2026-02-15".into(),
            accession_no: "0000320193-26-000001".into(),
            prev_accession: Some("0000320193-25-000001".into()),
            added_paragraphs: 1,
            removed_paragraphs: 1,
            jaccard_churn: Some(0.20),
            risk_keywords: Some("material weakness".into()),
            excerpt: Some("We <script>identified</script> a material weakness".into()),
            extraction_confidence: "full".into(),
            has_risk_keywords: true,
            is_high_churn: false,
            edgar_url: Some(
                "https://www.sec.gov/Archives/edgar/data/320193/000032019326000001/0000320193-26-000001-index.htm"
                    .into(),
            ),
            modal_hardening_count: 0,
            priority_score: 0.0,
            thesis_drift_excerpt: None,
            redline_tokens: vec![
                RedlineToken { kind: RedlineKind::Unchanged, text: "Controls were".into() },
                RedlineToken { kind: RedlineKind::Removed, text: "effective".into() },
                RedlineToken { kind: RedlineKind::Added, text: "remediated after <alert> review".into() },
            ],
            redline_truncated: false,
            period_end: Some("2025-12-31".into()),
            prev_filing_date: Some("2025-02-15".into()),
            diff_baseline: Some("FY25 vs FY24".into()),
            is_material: true,
            suppressed_reason: None,
            raw_added_paragraphs: Some(1),
            raw_removed_paragraphs: Some(1),
        }];

        let mut quiet_d = base_dossier("SAFE", "Safe Co").await;
        quiet_d.triage_bucket = TriageBucket::QuietThesisIntact;

        let dossiers = vec![action_d, quiet_d];
        let html = render_watchlist_briefing_html(&dossiers);
        assert!(!html.contains("<script"));
        assert!(!html.contains("http://"));
        assert!(html.contains("@media print"));
        assert!(html.contains("Action / Review Required (1)"));
        assert!(html.contains("Quiet — Thesis Intact (1)"));
        assert!(html.contains("<del>effective</del>"));
        assert!(html.contains("<ins>remediated after &lt;alert&gt; review</ins>"));
        assert!(html.contains("data-flag=\"buyback_mirage\""));
        assert!(html.contains("data-flag=\"refinancing_cliff\""));
        assert!(html.contains("https://www.sec.gov/Archives/edgar/data/320193/000032019326000001/0000320193-26-000001-index.htm"));
        assert!(html.contains("apewisdom (upstream_http_error"));

        let md = render_watchlist_briefing_markdown(&dossiers);
        assert!(md.contains("## Action / Review Required (1)"));
        assert!(md.contains("## Quiet — Thesis Intact (1)"));
        assert!(md.contains("~~effective~~ **+remediated"));
        assert!(md.contains("`buyback_mirage`"));
        assert!(md.contains("`refinancing_cliff`"));
    }

    #[tokio::test]
    async fn briefing_marks_truncated_redlines() {
        let mut action_d = base_dossier("TRUNC", "Truncated Corp").await;
        action_d.triage_bucket = TriageBucket::ActionReviewRequired;
        action_d.fundamental_context.filing_text_diffs = vec![FilingTextDiffSummary {
            form: "10-Q".into(),
            period_key: "2026Q1".into(),
            item_code: "liquidity".into(),
            filing_date: "2026-05-01".into(),
            accession_no: "0000320193-26-000002".into(),
            prev_accession: Some("0000320193-25-000002".into()),
            added_paragraphs: 1,
            removed_paragraphs: 1,
            jaccard_churn: Some(0.15),
            risk_keywords: None,
            excerpt: Some("Debt covenant clause expanded".into()),
            extraction_confidence: "full".into(),
            has_risk_keywords: false,
            is_high_churn: false,
            edgar_url: None,
            modal_hardening_count: 0,
            priority_score: 0.0,
            thesis_drift_excerpt: None,
            redline_tokens: vec![
                RedlineToken {
                    kind: RedlineKind::Unchanged,
                    text: "Debt covenant".into(),
                },
                RedlineToken {
                    kind: RedlineKind::Added,
                    text: "expanded".into(),
                },
            ],
            redline_truncated: true,
            period_end: Some("2026-03-31".into()),
            prev_filing_date: Some("2025-05-01".into()),
            diff_baseline: Some("Q1 vs Q1".into()),
            is_material: true,
            suppressed_reason: None,
            raw_added_paragraphs: Some(1),
            raw_removed_paragraphs: Some(1),
        }];

        let dossiers = vec![action_d];
        let html = render_watchlist_briefing_html(&dossiers);
        assert!(
            html.contains("[truncated]"),
            "HTML briefing must indicate truncated redlines: {html}"
        );
        let md = render_watchlist_briefing_markdown(&dossiers);
        assert!(
            md.contains("*(truncated)*"),
            "Markdown briefing must indicate truncated redlines: {md}"
        );
    }

    #[tokio::test]
    async fn markdown_filing_diff_falls_back_to_excerpt_when_redline_tokens_empty() {
        let mut d = base_dossier("EXCP", "Excerpt Corp").await;
        d.triage_bucket = TriageBucket::ActionReviewRequired;
        d.fundamental_context.filing_text_diffs = vec![FilingTextDiffSummary {
            form: "10-K".into(),
            period_key: "FY2025".into(),
            item_code: "risk_factors".into(),
            filing_date: "2026-02-15".into(),
            accession_no: "0000320193-26-000009".into(),
            prev_accession: Some("0000320193-25-000009".into()),
            added_paragraphs: 1,
            removed_paragraphs: 0,
            jaccard_churn: Some(0.1),
            risk_keywords: None,
            excerpt: Some("Fallback risk excerpt.".into()),
            extraction_confidence: "full".into(),
            has_risk_keywords: false,
            is_high_churn: false,
            edgar_url: None,
            modal_hardening_count: 0,
            priority_score: 1.0,
            thesis_drift_excerpt: None,
            redline_tokens: vec![],
            redline_truncated: false,
            period_end: Some("2025-12-31".into()),
            prev_filing_date: Some("2025-02-15".into()),
            diff_baseline: Some("FY25 vs FY24".into()),
            is_material: true,
            suppressed_reason: None,
            raw_added_paragraphs: Some(1),
            raw_removed_paragraphs: Some(0),
        }];
        let md = render_watchlist_briefing_markdown(&[d]);
        assert!(md.contains("> Fallback risk excerpt."), "{md}");
    }
}
