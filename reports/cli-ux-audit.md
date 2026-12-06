# CLI UX audit

No code changed. This is a static source audit supplemented by `--help` output. All values in the mockups are illustrative.

## Top five highest-impact issues

### 1. Partial data can look complete—or even “successful”

**Evidence:** `src/cli.rs:266-347`, `src/service/sync.rs:49-100`

- `sync` prints `synced N ticker(s) successfully` even when `SyncStatusReport.source_errors` contains failures.
- `macro` and `analyze` print source errors only at the bottom, after pages of apparently authoritative figures.
- `status` omits stored source errors from its human output.
- `watch add` can leave CIK or Wikipedia fields unresolved without explaining that registration succeeded but enrichment was incomplete.
- `-` is used for every missing value, conflating “not reported,” “not configured,” “insufficient history,” and “temporarily unavailable.”

**Proposal:** Put data health beside the summary:

```text
Data status: PARTIAL — Finnhub unavailable; cached values shown where possible
```

Use explicit states:

- `Not reported` — source returned no value.
- `Limited history` — metric exists, but sample guards prevent interpretation.
- `Not configured` — optional provider credentials are absent.
- `No linked market` — prediction-market section is not applicable yet.
- `Unavailable` — request or parsing failed.
- `Cached · updated 2h ago` — stale fallback, not fresh data.

Never call a partial sync “successful.” Use **“Completed with warnings”** and retain the detailed source errors.

---

### 2. `analyze` and `macro` are diagnostic dumps rather than readable research views

**Evidence:** `src/cli.rs:266-303`, `src/cli.rs:349-694`

The output has useful evidence, but:

- No short summary answers “what is unusual here?”
- Raw concepts such as `wiki_attention_spike` expose implementation names.
- Long metric lists have inconsistent visual alignment.
- Important contradictions—such as crowded attention alongside insider buying—are buried among routine metrics.
- Source warnings appear after the user has already interpreted the numbers.

**Proposal:** Add a factual summary, not an investment recommendation or synthetic score:

```text
CROWD ATTENTION   Wikipedia views: 99th percentile of 90-day history
POSITIONING       FINRA short-volume share: 94th percentile
CASH / INSIDERS   2 discretionary insider buyers
VALUATION         P/E: 92nd percentile of 5-year history
```

Follow it with aligned sections, translated flag names, source status, freshness, and a suggested next command.

---

### 3. Numbers, dates, and identifiers are not formatted for finance users

**Evidence:** `src/cli.rs:696-723`

Current helpers provide decimal precision but not financial presentation:

- `1250000` instead of `$1.25M` or `$1,250,000`.
- `0.6200` instead of `62.0%` for prediction-market YES probability.
- `92.0th` instead of `92nd percentile`.
- Raw Unix timestamps in watchlist JSON and RFC3339 timestamps throughout human output.
- No consistent treatment of negative zero, non-finite values, or units.
- Large dollar values and per-share values need different abbreviation rules.

**Proposal:** Centralize human-only formatters:

| Data | Human output |
|---|---|
| Share price | `$182.44` |
| Price change | `+$2.29 (+1.27%)` |
| Large dollar amount | `$1.25M` |
| Contract count | `+12,345 contracts` |
| Probability | `62.0%` |
| Percentage-point change | `+2.4 pp` |
| Percentile | `92nd percentile` |
| Timestamp | `14 Feb 2026, 15:30 UTC` |
| Missing value | Context-specific explanation |

JSON must retain numeric values and machine-readable timestamps.

---

### 4. Errors describe implementation failures, not what the user should do

**Evidence:** `src/error.rs:7-40`, `src/main.rs:7-22`

Messages such as `database lock poisoned`, `blocking task failed`, and `json error` are not actionable. HTTP failures can also expose URLs and response fragments that distract from the actual problem.

**Proposal:** Render errors differently at the CLI boundary while preserving existing MCP error serialization:

```text
Could not refresh Finnhub data.

Finnhub is temporarily rate-limiting requests. Cached figures remain available.

How to fix:
  Wait about a minute, then run: cvc analyze NVDA --refresh
```

Keep technical details in debug logs rather than making users parse them.

---

### 5. The workflow is hard to discover, and interactive output is inconsistent

**Evidence:** `src/cli.rs:7-99`, `src/cli.rs:180-247`

- Arguments such as `<SYMBOL>`, `<QUERY>`, and `<EXTERNAL_ID>` have no help descriptions.
- Valid `scan --sort-by`, venue, and relation values are not shown in help.
- `--refresh` does not explain that it bypasses cached data.
- `sync` says “batch-refresh,” although it uses normal cache TTLs rather than forcing refresh.
- `link`, `watch add`, and `watch remove` print raw JSON while other commands print human text.
- Empty watchlists and no-result searches provide no next step.
- `watch remove` gives no warning that deleting a ticker cascades into its local metrics, dossier history, and market links.

**Proposal:** Provide a guided default help screen, consistent interactive output, explicit `--json`, and one relevant next command after each workflow.

---

## Command-by-command audit

### `cvc analyze <SYMBOL>`

**Before**

```text
NVIDIA (NVDA)
As of 2026-02-14T15:30:00Z | Days since sync: 0

Market: price 182.44 (+1.27%, +2.29) prev close 180.15 [Ok]
Empirical flags: wiki_attention_spike, valuation_top_quintile_5y
Wikipedia: avg_7d_views_per_day 12400.0 | percentile_90d 99.0th
...
Warning: finnhub: HTTP 429: ...
```

**After**

```text
NVIDIA (NVDA)                         14 Feb 2026, 15:30 UTC
Data status: PARTIAL — 1 source unavailable; cached values shown

KEY SIGNALS — factual indicators, not a recommendation
  Crowd attention   Wikipedia views: 99th percentile of 90-day history
  Positioning       FINRA short-volume share: 94th percentile
  Insiders          2 discretionary buyers
  Valuation         P/E: 92nd percentile of 5-year history

MARKET
  Price             $182.44   +$2.29 (+1.27%)
  Previous close    $180.15

ATTENTION
  Wikipedia views   12,400/day, 7-day average
  Comparison        99th percentile of 90-day history

...remaining evidence sections...

SOURCE WARNING
  Finnhub: Temporarily rate-limited. Cached fundamentals retained.

Next: cvc search-markets "NVIDIA"
Raw data: cvc analyze NVDA --json
```

Also translate every empirical flag and label FINRA short volume clearly as **short-volume share, not short interest**.

---

### `cvc scan`

**Before**

```text
NVDA | flags 5 | wiki_attention_spike,... | finra_10d 0.224 | insider_net +1250000 | buy 88.0% | odds 0.120
AAPL | flags 1 | valuation_bottom_quintile_5y | finra_10d - | insider_net - | buy 62.0% | odds -
```

**After**

```text
WATCHLIST SCAN
2 companies · Sorted by signal count · Cached data only

Symbol  Signals  FINRA short vol.  Insider net flow  Buy ratings  Odds move, 7d
NVDA    5        22.4%             +$1.25M           88.0%        12.0 pp
AAPL    1        Limited history   Not reported      62.0%        Not available

FINRA short-volume share is not short interest.

Next: cvc analyze NVDA
Sort: cvc scan --sort-by insider_first --limit 10
```

Help should enumerate the existing sort values:

```text
flag_count, wiki_first, finra_first, insider_first,
analyst_first, prediction_first
```

Prefer human-friendly aliases such as `flag-count`, while retaining existing values for compatibility. Reject invalid values and non-positive limits before scanning.

---

### `cvc search-markets <QUERY>`

**Before**

```text
polymarket | fed-cut-june | Will the Fed cut rates by June? | yes 0.6200 | vol 1250000 | https://...
kalshi | FED-26JUN | Fed rate cut by June? | yes 0.5900 | vol 840000 | https://...
```

**After**

```text
PREDICTION MARKETS — “Fed rate cut”
2 matches across Polymarket and Kalshi

1. Will the Fed cut rates by June?
   Venue: Polymarket · YES: 62.0% · Volume: $1.25M
   Contract ID: fed-cut-june

2. Fed rate cut by June?
   Venue: Kalshi · YES: 59.0% · Volume: $840K
   Contract ID: FED-26JUN

Link a market:
  cvc link NVDA polymarket fed-cut-june "Will the Fed cut rates by June?"
```

For no matches:

```text
No active markets matched “NVDA earnings”.

How to fix:
  Try fewer words, a company name, or --venue all.
```

---

### `cvc link <SYMBOL> <VENUE> <EXTERNAL_ID> <TITLE>`

**Before**

```json
{
  "linked_market": {
    "symbol": "NVDA",
    "venue": "polymarket",
    "external_id": "fed-cut-june",
    "relation": "macro"
  },
  "snapshot": {
    "yes_prob": 0.62
  },
  "source_errors": []
}
```

**After**

```text
Linked prediction market to NVDA

  Market       Will the Fed cut rates by June?
  Venue        Polymarket
  Relationship Macro
  YES          62.0%
  Volume       $1.25M
  Updated      14 Feb 2026, 15:30 UTC

Next: cvc analyze NVDA --refresh
```

Add `--json` for scripts. Preserve the existing JSON object and `source_errors`.

---

### `cvc watch add <SYMBOL>`

**Before**

```json
{
  "symbol": "NVDA",
  "name": "NVIDIA",
  "cik": "0001045810",
  "wiki_slug": "Nvidia",
  "added_at": 1771083000
}
```

**After**

```text
NVDA is on your watchlist

  Company       NVIDIA
  SEC company   0001045810
  Wikipedia     Nvidia
  Added         14 Feb 2026

Next: cvc sync NVDA
```

If enrichment fails:

```text
NVDA is on your watchlist, but some company details are incomplete.

  SEC company   0001045810
  Wikipedia     Not found yet

How to fix:
  Retry with: cvc sync NVDA
  Or specify a page: cvc watch add NVDA --wiki-slug Nvidia
```

---

### `cvc watch remove <SYMBOL>`

**Before**

```json
{
  "symbol": "NVDA",
  "removed": true
}
```

**After**

```text
Remove NVDA from your watchlist?

This permanently deletes its local metrics, dossier history, and linked
prediction markets. [y/N]

Removed NVDA and its local history.

Re-add later with: cvc watch add NVDA
```

Prompt only in an interactive terminal. Provide `--yes` for deliberate non-interactive deletion. If the ticker is absent, say **“NVDA is not on your watchlist; nothing was removed.”**

---

### `cvc watch list`

**Before**

```text
NVDA | NVIDIA | cik 0001045810 | wiki Nvidia
AAPL | Apple | cik - | wiki -
```

An empty watchlist prints nothing.

**After**

```text
WATCHLIST — 2 companies

Symbol  Company  SEC company  Wikipedia    Added
NVDA    NVIDIA   0001045810   Nvidia       14 Feb 2026
AAPL    Apple    Not found    Not linked   12 Feb 2026

Next: cvc sync
Then: cvc scan
```

Empty state:

```text
Your watchlist is empty.

Get started:
  1. cvc watch add NVDA
  2. cvc sync NVDA
  3. cvc analyze NVDA
```

---

### `cvc macro`

**Before**

```text
MACRO REGIME
As of 2026-02-14T15:30:00Z | Days since sync: 0

ES | report 2026-02-10 | noncomm net 12345 | pct OI 4.20 | 4w +1200 | pctl 92.0th
...
Warning: cftc: request failed: ...
```

**After**

```text
US MACRO DASHBOARD                    14 Feb 2026, 15:30 UTC
Data status: PARTIAL — CFTC refresh failed; cached positions shown

FUTURES POSITIONING
Asset  Report date  Non-commercial net  % open interest  4w change  52w range
ES     10 Feb 2026  +12,345 contracts   +4.20%           +1,200     92nd pctl
ZN     10 Feb 2026  -8,420 contracts    -2.10%           +640       31st pctl

PREDICTION MARKETS
Market                         YES     7d move    Volume
Fed cut by June?               62.0%   +2.4 pp    $1.25M

SOURCE WARNING
  CFTC: Could not refresh positions. Cached data remains available.

Next: cvc macro --refresh
Raw data: cvc macro --json
```

Explain “non-commercial” once as large-speculator positioning. Replace generic `Days since sync` with the actual cache/report freshness where possible.

---

### `cvc sync [SYMBOLS]...`

**Before**

```text
synced 2 ticker(s) successfully
Days since last sync: 0
```

This can be printed despite source failures.

**After**

```text
WATCHLIST UPDATE — COMPLETED WITH WARNINGS

  Companies processed   2
  Sources refreshed     14
  Source warnings       1

Cached values were retained where available.

WARNING
  Finnhub: Rate limit reached. Quotes and fundamentals may not be current.

Next: cvc scan
Retry failed sources: cvc sync NVDA
```

Successful case:

```text
WATCHLIST UP TO DATE
2 companies processed · All configured sources refreshed

Next: cvc scan
```

Clarify help text: normal `sync` respects cache TTLs; it does not force every source to refresh.

---

### `cvc status`

**Before**

```text
db: C:\Users\...\data.db
cache: 12 entries, 10 active
days_since_sync: 0
optional_sources:
sec_custom_ua: false
wiki_custom_ua: false
finnhub_configured: false
```

**After**

```text
LOCAL DATA
  Database       C:\Users\...\data.db
  Watchlist      2 companies
  Cache          10 active entries, 2 expired
  Last update    14 Feb 2026, 15:30 UTC

DATA SOURCES
  SEC / Wikipedia       Available
  Finnhub               Not configured
  Seeking Alpha         Disabled · optional
  SEC identity          Using default contact
  Wikipedia identity    Using default contact

LAST UPDATE WARNING
  Finnhub: Not configured. Quotes, valuation, and analyst sections are limited.

How to fix:
  Add FINNHUB_API_KEY to ~/.crowd-vs-cash/.env, then run cvc sync.
```

Do not print credentials or full authenticated URLs.

---

### `cvc mcp`

This command is already machine-oriented and should not receive human tables or colored output.

**Before**

```text
Run as an MCP server over stdio
(for Antigravity, Claude Code, Codex, Cursor, Gemini CLI)
```

**After**

```text
Advanced: connect cvc to an AI assistant using MCP over stdio.

Standard output is reserved for JSON-RPC messages.
For setup instructions, see README.md.
```

Keep logs on stderr and preserve all MCP schemas, field names, numeric values, enums, `null`s, and structured `source_errors`.

---

## Error-message proposal

| Current style | Proposed human message and recovery |
|---|---|
| `http error: error sending request...` | “Could not reach the data provider. Check your internet or proxy connection, then retry. Cached data is unchanged.” |
| `source error (finnhub): HTTP 429` | “Finnhub is rate-limiting requests. Wait about a minute and retry with `--refresh`.” |
| `FINNHUB_API_KEY not configured` | “Finnhub is not configured. Add `FINNHUB_API_KEY` to `~/.crowd-vs-cash/.env`; other public sources remain available.” |
| `database error: database is locked` | “The local database is in use. Close other running cvc commands and retry.” |
| `database lock poisoned` | “An internal database operation was interrupted. Retry the command; no remote data was changed.” |
| `json error: expected...` | “A provider returned an unexpected response format. Retry later or update cvc. Cached data is unchanged.” |
| `unsupported venue` | “Choose `polymarket` or `kalshi`.” |
| `unsupported sort field` | “Choose one of the supported sort fields shown by `cvc scan --help`.” |

Implement this in a CLI error renderer rather than globally changing `CvcError::Display`, because MCP currently serializes those strings.

---

## Implementation plan

### Quick Wins

1. **Make status reporting truthful**
   - Change partial sync output to “Completed with warnings.”
   - Surface source warnings in `status`.
   - Put data health near the top of `analyze` and `macro`.
   - Add empty-watchlist and no-search-results guidance.

2. **Add shared human formatters**
   - Currency, compact money, integers, percentages, percentage points, percentiles, and UTC dates.
   - Handle missing and non-finite values consistently.
   - Keep per-share values unabbreviated and large monetary values compact.
   - Use them only in human output.

3. **Improve help and validation**
   - Describe every positional argument and option.
   - Document cache behavior and sort/venue/relation choices.
   - Add examples to root help and README workflows.
   - Validate enums and positive limits through argument parsing where practical.

4. **Add common error recovery**
   - Map configuration, rate-limit, connectivity, database-lock, and invalid-argument failures to plain-English messages with a `How to fix` block.
   - Retain technical details in debug logs.

5. **Add next-step hints**
   - `watch add` → `sync`
   - `sync` → `scan`
   - `scan` → `analyze`
   - `search-markets` → `link`
   - `link` → `analyze --refresh`

### Structural Improvements

1. **Create a dedicated CLI presentation layer**
   - Keep service models and MCP serializers unchanged.
   - Add aligned tables, translated signal names, section headings, and factual summary blocks.
   - Use green/yellow/red status indicators only on interactive terminals, with text labels retained for accessibility and `NO_COLOR`.

2. **Standardize human versus machine output**
   - Add `--json` to `link`, `watch add`, and `watch remove`.
   - Interactive terminals default to human output.
   - Preserve legacy JSON for redirected output from those commands to avoid breaking scripts.
   - Existing `--json` schemas and MCP JSON-RPC remain stable.

3. **Protect destructive removal**
   - Add an interactive confirmation explaining cascade deletion.
   - Add `--yes` for automation.
   - Test absent tickers, declined confirmation, piped operation, and JSON behavior.

4. **Improve structured error metadata**
   - Preserve source, HTTP status/category, configuration state, and cache-fallback availability as structured information.
   - Avoid classifying errors by fragile message substring matching.
   - Keep machine error payloads backward-compatible.

5. **Add output-focused tests**
   - Formatter edge cases: negative values, negative zero, large amounts, percentiles, missing values, NaN/infinity.
   - Golden tests for human summaries, empty states, and partial-source warnings.
   - Compatibility tests proving JSON field shapes and MCP outputs do not change.
   - Help tests showing valid choices and recovery examples.

---

Not checked: live network responses or destructive commands; terminal widths and real JSON consumers still need verification during implementation.

**Next step:** Choose which items to implement first.
