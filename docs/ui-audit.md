# CLI UI Audit — Human-Readable Output & Formatting Code Paths

Empirical audit of every CLI command's rendered output against the minimalist /
professional checklist (high data-ink ratio, institutional clarity, zero
clutter). No code was changed for this report.

- **Date:** 2026-12-08
- **Branch under audit:** `ui-improvements` (`cee73e9`)
- **Method:** read `rules/AGENTS.md`, `src/cli.rs`, `src/cli_output.rs`,
  `src/cli_style.rs`, `src/error.rs`, `src/service/dossier.rs`,
  `src/stats/diff.rs`, `src/stats/filing_diff.rs`, `src/stats/forensics.rs`,
  `tests/cli_tests.rs`, `src/mcp.rs`, `README.md`; then ran the real binary
  against a temp DB with `NO_COLOR=1` and network blocked to capture sparse-state
  output for `watch list`, `scan`, `status`, `diff`, `analyze`, `macro`,
  `search-markets`, and `sync`. The offline `analyze` capture reproduced every
  pattern on the checklist verbatim.

---

## 1. Per-Command Violation Table

### `cvc analyze` — dossier (empirically captured)

| View | Category | File:Line | Exact Current Output | Proposed Fix |
|---|---|---|---|---|
| VALUATION section | Missing-value noise | `cli_output.rs:664-682` | `P/E               — · 5y median — · —` | `join_present()` drops empty legs → `P/E  —`; collapse all-`—` rows to one muted `Missing: EV, P/E, Fwd P/E, P/B, EV/EBITDA, FCF yield, …` line |
| VALUATION `[NOT AVAILABLE]` | Sparse sections | `cli_output.rs:645-793` | 11 rows of `—` under `[NOT AVAILABLE]` | `fmt_section()` suppresses the metric template when status = NOT AVAILABLE; print only the `Note:` reason |
| ANALYST CONSENSUS | Missing-value noise | `cli_output.rs:829-877` | `Counts            — / — / — / — / —` and `Buy / sell        — / — · monthly change —` | suppress empty section body under NOT AVAILABLE; `join_present()` kills `· monthly change —` |
| ANALYST CONSENSUS | Split headers / positional decoding | `cli_output.rs:808-828` | header `Strong buy / buy / hold / sell / strong sell` then `Counts   9 / 8 / 3 / 0 / 0` | single row of labeled pairs: `Strong buy 9 · Buy 8 · Hold 3 · Sell 0 · Strong sell 0` (inline, no eye-counting) |
| EARNINGS REVISIONS | Dangling empty sub-segment | `cli_output.rs:896-918` | `EPS estimate      $4.10 · 30d — · 90d —` | `join_present()` → `EPS estimate  $4.10`; missing deltas folded into `Missing:` line |
| CROWD ATTENTION | Dangling empty sub-segment | `cli_output.rs:996-1030` | `Views / day       — (7d avg) · — (90d median)`, `Comparison        — · —` | same join/suppress treatment |
| NEWS ATTENTION | Dangling + pluralization | `cli_output.rs:1030-1056` | `Last 3 days       — clusters · — articles · — publishers`, `Comparison        — · — · catalyst share —` | suppress row when all missing; `fmt_plural` for real counts |
| RETAIL CHATTER | Dangling | `cli_output.rs:1058-1092` | `Rank              — · previous —`, `Mentions          — · previous — · —` | same |
| FINRA SHORT-VOLUME | Dangling | `cli_output.rs:1120-1157` | `Share             — (10d avg) · — (90d median) · — (latest)`, `Comparison        — vs 10d average · —` | same |
| MARKET | Redundant missing composite | `cli_output.rs:1355-1362` | `Change            — (—)` | single `—` when both parts missing |
| INSIDERS row | Column width drift | `cli_output.rs:1383-1410` (width 19) vs VALUATION block (18) vs FORENSICS (20) | `Discretionary buys 3 · …` (1-space gutter) | one `fmt_kv(rows, width)`; compute width from longest key + ≥2 spaces; unify dossier to one width |
| FUNDAMENTAL FORENSICS | Opaque 8-K labels | `cli_output.rs:1290-1301`, `filing_diff.rs:293-306`, `edgar/filings.rs:96-111` | `8-K 1.01   +1/-0` | `fmt_8k_item("1.01")` → `8-K · Material agreement  +1 new paragraphs`; explicit counter wording |
| FUNDAMENTAL FORENSICS | Jargon | `cli_output.rs:1216-1225` | `FCF / adj FCF     $2.1B -> $1.8B (SBC 14% ocf)` | `FCF $2.1B → adj. $1.8B (SBC 14% of OCF)`; arrow `→` not `->` |
| KEY SIGNALS | Note casing/jargon | `cli_output.rs:3335-3352` | `no quote, SEC XBRL, or Finnhub valuation metrics cached` (lowercase sentence fragment as cell value) | `fmt_note` capitalization rule for cell values |
| SINCE LAST SCAN | Raw slugs + opaque IDs + lowercase missing | `cli_output.rs:1602-1609`, `diff.rs:117-141` | `form4: 0001696841-26-000016 → 0001197647-26-000015`, `…unwrap_or("not reported")` | `fmt_filing_type` → `SEC Form 4: new filing (0001197647-26-000015)`; missing side omitted or `—` |
| SINCE LAST SCAN | Opaque market diffs | `cli_output.rs:1654-1657` | `polymarket:112979941438…879882796860277: newly available (3.6%)` | resolve `prediction_probability:<id>` via linked-market title: `Polymarket · Fed cut in March: newly available (3.6%)`; shorten ID only as fallback |
| SINCE LAST SCAN | Symbol jargon | `cli_output.rs:1626-1630` | `Δ -0.42` | plain minus, drop `Δ` |
| Section notes | Note casing / leaked implementation phrasing | `cli_output.rs` (reason strings) | `Note: nulled until 30 daily snapshots accumulate (4d)`; EARNINGS REVISIONS prints two consecutive `Note:` lines | `fmt_note()`: capitalize, humanize `(4d)` → `4 more days`, dedupe consecutive notes |
| MARKET header | Date drift | `cli_output.rs:4013-4024` | `MARKET [OK] · 13 Feb 2026, 20:00 UTC`; dossier banner `As of 08 Dec 2026, 05:29 UTC` | `2026-02-13 20:00 UTC` via `fmt_datetime()` |
| Whole dossier | Section hierarchy | — | 11 sections, one flat divider after banner only | consistent blank-line rhythm + one header/badge/note pattern via `fmt_section()` |

### `cvc scan` (captured)

| View | Category | File:Line | Exact Current Output | Proposed Fix |
|---|---|---|---|---|
| table row tail | Missing-value prose | `cli_output.rs:1731-1736` | `  └─ Not reported` | `└─ —` (or drop the line when no flags) |
| table Attention cell | Inconsistent missing token | `cli_output.rs:3908-3918` | `Not available` (12 chars) next to `—` cells in the same row | `—` everywhere in numeric columns; status words only in badges |
| subtitle | Pluralization + raw slug | `cli_output.rs:1686-1688` | `1 companies · Sorted by flag_count · Cached data only` | `fmt_plural` → `1 company`; map sort slug → `Flag count` |
| table | Jagged headers | `cli_output.rs:1690-1701` | `Symbol   Signals         Attention …` (single-space pad before 8-char symbol col) | guarantee ≥2 spaces between columns |
| `--diff` mode | Raw slugs/IDs + pluralization | `render_watchlist_diff:1484-1520` | `FOO · Actionable · 2026-02-13 → 2026-02-14`, `form4: 000169… → 000119…`, `1 tickers: no material change` | same `fmt_filing_type`/accession treatment; `fmt_plural` for `tickers:` |

### `cvc diff` (captured)

| View | Category | File:Line | Exact Current Output | Proposed Fix |
|---|---|---|---|---|
| empty state | — (OK) | `cli_output.rs:1464-1472` | `No snapshots yet. Run \`cvc analyze <SYMBOL>\` first.` | keep |
| full report | Raw filing diffs | `snapshot_diff_lines:1602-1609` | `form4: … → …`, `10q: … → …` | `SEC Form 4: new filing (0001197647-26-000015)` — resolve or shorten accessions |
| metric moves | Precision/unit drift | `format_metric_move:1599-1638`, `fmt_snapshot_value:1639-1652` | `{metric}: 12.4 → 13.1 (+5.6%)`, `Δ -0.42`, `{value:.1}%` vs `{value:.2}` default | route through `fmt_pct`/`fmt_money`/`fmt_pp`; pp as `{:+.1} pp` (`+5.8 pp`, not `+5.80 pp`) |

### `cvc macro` (captured + code)

| View | Category | File:Line | Exact Current Output | Proposed Fix |
|---|---|---|---|---|
| empty headlines | Missing prose | `cli_output.rs:2768-2770` | `Not reported.` | `—` |
| news surges fallback | Note casing | `cli_output.rs:2747-2751` | `Velocity note: no macro headlines cached…` | `fmt_note` |
| OPTIONAL SOURCES block | Raw lowercase slugs | `cli_output.rs:2777-2786`, `sync.rs:531` | `- finnhub (set FINNHUB_API_KEY for analyst ratings…)` | `fmt_source_label` → `Finnhub (set FINNHUB_API_KEY …)` |
| macro diff rows | Bracket noise | `cli_output.rs:2300-2360` | `[FRED] CPI        -0.20 pp  (2026-11-30 -> 2026-12-07)` | drop `[FRED]`/`[COT]` tags in favor of section grouping; `→` not `->` |
| catalysts | Unit/jargon | `cli_output.rs:2875-2885` | `CPI 2026-12-09 (1d est.)` | `CPI · 2026-12-09 · 1 day (estimated)` + `fmt_plural` |
| implied Fed path | — (OK: labeled inline) | `cli_output.rs:2395-2410` | `2026-01-28: Cut: 45.2% \| Hold: 54.8% \| Hike: 0.0%  (12 contracts)` | keep |
| section statuses | Structural gap | `cli_output.rs:2234` | banner ignores macro section statuses (`Not available` sections under a warnings-only PARTIAL) | feed macro section statuses into `summarize_status()` like the dossier |

### `cvc watch add | remove | list` (captured list; add/remove are TTY-gated per README)

| View | Category | File:Line | Exact Current Output | Proposed Fix |
|---|---|---|---|---|
| watch list row | Inconsistent missing token | `cli_output.rs:2160-2173` vs `render_watch_added:2019-2031` | `Not found` (list) vs `Not found yet` (add) for the same empty CIK | one shared wording |
| watch list row | Date drift | `cli_output.rs:2142-2156` | `08 Dec 2026, 05:25 UTC` | `fmt_datetime` ISO |
| watch list | Gutter | `cli_output.rs:2148-2156` | `Symbol    Company  SEC company   Added` (uneven 1–2 spaces) | table header helper with ≥2-space rule |
| watch add | width 14 KV | `cli_output.rs:1996-2040` | width 14 vs 13 (link) vs 18/19/20/22 elsewhere | unify via `fmt_kv` |

### `cvc search-markets` (captured empty state; code for populated)

| View | Category | File:Line | Exact Current Output | Proposed Fix |
|---|---|---|---|---|
| subtitle | Awkward plural | `cli_output.rs:1833` | `0 match(es)` | `fmt_plural` → `No matches` / `1 match` / `5 matches` |
| row detail | Raw external ID leak | `cli_output.rs:1944` | `Contract ID: polymarket:112979941438829737800400495517316534522150056152145374913362684879882796860277` | shorten: `Polymarket · id …277` (muted) or resolve to title when linked |
| row detail | Raw category slug | `cli_output.rs:1947` | `Matched via: rates_and_inflation` | `Matched: Rates & inflation` via `MACRO_MARKET_CATEGORIES` display names |
| row detail | Casing / unit spacing | `cli_output.rs:1930-1934` | `wide spread: 0.4pp` (lowercase start mid-line), `24h move: +5.1pp` | `Wide spread 0.4 pp`; `+5.1 pp` |
| signals tail | URL indent drift | `cli_output.rs:1948` vs 1940 | `URL:` indented 3 spaces here, 4 elsewhere | one indent constant |
| Venue / End date | Date drift | `cli_output.rs:1868-1878` | `Kalshi` / `13 Feb 2026, 20:00 UTC` | date → ISO |

### `cvc link` (code)

| View | Category | File:Line | Exact Current Output | Proposed Fix |
|---|---|---|---|---|
| Updated row | Missing prose | `cli_output.rs:2000-2003` | `Updated           Not available` | `—` |
| Initial quote | — (intentional prose, keep) | `cli_output.rs:2005-2012` | `Not available — retry with cvc analyze FOO --refresh` | keep (sentence context) |
| KV width 13 | width drift | `cli_output.rs:1966-1993` | — | unify |

### `cvc sync` / `cvc status` (captured)

| View | Category | File:Line | Exact Current Output | Proposed Fix |
|---|---|---|---|---|
| status `.env` hint | Path style | `cli_output.rs:3103-3110` | `Add FINNHUB_API_KEY to C:/…/cvc-audit\.env` (mixed separators) | forward-slash path or quote it |
| SOURCE WARNINGS | Raw lowercase source slugs | `error.rs:255-283` + captured | `- yahoo: Refresh failed…`; `treasury:tga`, `news_velocity`, `rss_local` fall through raw | extend `source_label`: `yahoo`→`Yahoo Finance`, `treasury*`→`US Treasury`, `news_velocity`, `retail_chatter`, `rss_local`, `prediction_markets` |
| status section list | Mixed naming | `cli_output.rs:3020-3030` | `SEC / Wikipedia`, `Finnhub`, `FRED`, `Seeking Alpha` (good) | keep |

### CLI error messages (`error.rs` `cli_message`, `render_cli_error`)

| View | Category | File:Line | Exact Current Output | Proposed Fix |
|---|---|---|---|---|
| InvalidArg errors | naming | `cli.rs:38-58, 71-75` | `Unsupported venue '{venue}'. Choose all, polymarket, or kalshi.` | argument values are input tokens (acceptable), but use formal names in the suggestion list |
| source errors | naming | `error.rs:145-195` | `Finnhub is temporarily rate-limiting requests…` (good) | route all through `source_label` once missing slugs are added |
| error format | — (good) | `error.rs:145-149` | `How to fix:` block, recovery steps, redaction | keep |

## 2. Contract Conflicts (preference/compatibility calls)

| Change | Documented/Pinned Contract | Call needed |
|---|---|---|
| Headline format `[H01] YYYY-MM-DD [Publisher] Title` | `README.md:125` documents it verbatim; pinned in `cli_output.rs:4947-5099` | If de-bracketed, README must change. Recommendation: **keep `[H01]` IDs** (cross-referenced, uniquely numbered). |
| Date format `13 Feb 2026, 20:00 UTC` | Pinned: `cli_output.rs:4168`, `:4075`; not documented in README prose | ISO switch touches 2 test pins; no README conflict. |
| `fmt_wiki_pctl` status words (`Not available`/`Limited history`/`Check source`) in scan cells | Pinned `cli_output.rs:4184-4185` | Replace with `—` in numeric columns; update pins. Status words remain only in badges. |
| `fmt_opt_f64(NaN) == "Not available"` | Pinned `cli_output.rs:4055` | → `—`. |
| `watch add/list/remove`, `link` auto-JSON when piped | Documented `README.md:123` | Unaffected. |
| `--json` outputs | `skills/contrarian-scan` references JSON field names only; `src/mcp.rs` has **zero** imports of `render_*`/`fmt_*` (verified) | Human-only changes are contract-safe. Exception: `valuation.status` JSON now correctly reports `thin` where P/E missing (commit `cee73e9`); skills already document `thin` = partial coverage. |
| `--diff` human text | `cli_output.rs:4247` pins only the header line (`SINCE LAST SCAN · 2026-02-13 → 2026-02-14 · Actionable`); body lines unpinned | Free to reword body lines. |

## 3. Shared Primitive Design

New module **`src/cli_format.rs`** (formatting domain; `cli_style.rs` stays
theme/wrap/width). `src/cli_output.rs` (5,445 lines; 70 inline `kv_line` calls;
43 `style_missing_or_*` sites; ~20 formatters each carrying their own
`"Not available"` fallback) becomes the composition layer.

```rust
pub const DASH: &str = "—";                                   // replaces MISSING + all "Not available"/"Not reported" fallbacks

pub fn fmt_source_label(source: &str) -> &'static str;         // moves + extends error.rs:source_label
pub fn fmt_filing_type(event: &str) -> String;                 // form4→"SEC Form 4", 10q→"SEC Form 10-Q", 10k→"SEC Form 10-K", 8k→"SEC Form 8-K", sc13d→"SEC Schedule 13D"
pub fn fmt_8k_item(code: &str) -> &'static str;                // "1.01"→"Material agreement", … all 11 codes in edgar/filings.rs:is_priority_8k_item
pub fn fmt_market_ref(venue: &str, external_id: &str, title: Option<&str>) -> String;

pub fn join_present(parts: &[Option<String>]) -> String;       // " · " separator, drops None/empty legs, never leaves "· —" or " · ·"
pub struct KvRow { pub key: String, pub value: String }
pub fn fmt_kv(rows: &[KvRow], theme: &Theme) -> String;        // width = max key len + ≥2 spaces; sparse collapse support
pub fn fmt_section(out:&mut String, title:&str, status:Option<MetricStatus>, as_of:Option<&str>,
                   rows:&[KvRow], notes:&[String], theme:&Theme) -> String;
//   - status==Missing: populated rows only, then one muted "Missing: a, b, c" line (or just notes when nothing is populated)
//   - enforces gutter + muted note styling + badge coloring uniformly

pub fn fmt_date(raw: &str) -> String;                          // "2026-02-13"
pub fn fmt_datetime(raw: &str) -> String;                      // "2026-02-13 20:00 UTC"
pub fn fmt_plural(n: usize, one: &str, many: &str) -> String;  // "1 company" / "3 companies"; "No matches" for 0
pub fn fmt_compact_usd(value: f64) -> String;                  // extended: T tier ($1.68T)
pub fn fmt_pct(v: f64) -> String;  pub fn fmt_pp(v: f64) -> String; // single precision source: .1 for both (53.9%, +5.8 pp)
pub fn fmt_note(reason: &str) -> String;                       // capitalize, humanize "(4d)" tokens, unify punctuation
pub fn summarize_status(statuses: &[MetricStatus], errors: usize) -> String; // moves append_data_status logic; used by analyze AND macro
```

Estimated elimination from `src/cli_output.rs`: **~450 lines** (70 × ~7-line
`kv_line` literals → `KvRow` arrays), **~80 lines** (per-formatter
`"Not available"` branches → `DASH`), **~150 lines** (inline dot-join `format!`
chains → `join_present`), **~60 lines** (section-header/note/reason boilerplate
→ `fmt_section`), plus FRED/COT label-width alignment folded into one table
helper (~40 lines). Net: roughly **700–800 lines** and every rule lands in one
place.

## 4. Falsifiable Test Plan

**Primitive unit tests (`src/cli_format.rs`):**

1. `join_present`: `[Some("a"), None, Some("b")]` → `"a · b"`; `[None, None]` → `""` (never `· —`); all provided → `a · b · c`.
2. `fmt_filing_type`: table-driven — `form4→SEC Form 4`, `10q→SEC Form 10-Q`, `10k→SEC Form 10-K`, `8k→SEC Form 8-K`, `sc13d→SEC Schedule 13D`, unknown → title-cased fallback.
3. `fmt_8k_item`: all 11 codes in `is_priority_8k_item` map to non-raw names; unknown code → readable fallback (never bare `1.01`).
4. `fmt_source_label`: `yahoo→Yahoo Finance`, `news_velocity`, `rss_local`, `treasury:tga`→`US Treasury`, plus the existing 11 mappings.
5. `fmt_kv`: gutter ≥2 spaces for every row; identical width for mixed key lengths; missing-row collapse produces exactly one `Missing:` line under the sparse rule.
6. `fmt_plural`: `0→No matches`, `1→1 match`, `2→2 matches`; `1 company/2 companies`.
7. `fmt_compact_usd`: `1.68e12 → "$1.68T"`, `1684.2e9 → "$1.68T"` (the checklist's `$1684.20B` case), `-2.29 → "-$2.29"`.
8. `fmt_pct`/`fmt_pp`: `53.9 → "53.9%"`, `5.8 → "+5.8 pp"` (one decimal, both).
9. `fmt_datetime`: RFC3339 → `2026-02-13 20:00 UTC`; date-only → `2026-02-13`; unparsable → raw echo (never `Not available`).

**Rendered-output invariants (existing fixtures, all commands):**

10. Regex sweep over every `render_*` output (sparse offline dossier + golden fixture dossier, scan empty/full, macro full/compact/`--section`/`--diff`, watch list/add/remove, search-markets populated/empty, link, sync, status, `render_cli_error` for every `CvcError` variant): assert **zero** matches of `Not reported`, `Not available`, `not reported`, `match(es)`, and `\b(form4|form8k|form10k|form10q|sc13d)\b|\b(polymarket|kalshi|finra|edgar|cftc|fred|finnhub|apewisdom):` in human text (JSON modes excluded).
11. Assert zero matches of `· —`, `· Not `, ` / —`, `·  ·`, `→ Not` (dangling/empty sub-segment ban), and no single-space KV gutters.
12. Sparse `analyze` fixture: VALUATION contains **no** `—` rows and exactly one `Missing:` line; `[NOT AVAILABLE]` sections contain only the `Note:` reason.
13. Diff test with a seeded `form4`/`10q` transition + `prediction_probability:<id>` move: assert `SEC Form 4: new filing (…)` and market-title resolution (title in DB) with shortened-ID fallback (title absent).
14. Date invariant: no `NN Mon YYYY` pattern anywhere in human renders; `YYYY-MM-DD` present.
15. Rollup invariant: for every fixture, banner status equals `summarize_status(section statuses, errors)` computed from the rendered badges themselves (extract `[NOT AVAILABLE]`/`[LIMITED HISTORY]`/`[CHECK SOURCE]` counts from the output) — catches drift between the status list and rendered sections.
16. NO_COLOR/non-TTY: extend the `tests/cli_tests.rs` harness (every command with `NO_COLOR=1`, redirected stdout) to assert no `\x1b[` bytes and that `--json` outputs parse untouched; `cvc mcp` stays zero-coupled.

## Proposed Execution Order (pending approval)

1. `src/cli_format.rs` primitives + mechanical `cli_output.rs` migration (no behavior change).
2. Join/suppress rules + sparse-section collapse.
3. Naming, filing, date, and number normalization + `source_label` extension.
4. Test additions; README and test-pin updates for the date format.

Each step lands with the full test suite green.
