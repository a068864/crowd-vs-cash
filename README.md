# Crowd vs. Cash (`cvc`)

<p align="center">
  <b>English</b> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.zh-TW.md">繁體中文</a>
</p>

![Crowd vs. Cash banner](cvc_banner.jpg)

**Compare market hype against real-money positioning, right inside your AI assistant.**

When everyone is euphoric—or panicking—about a stock, it's hard to tell whether the story is already priced in or whether insiders and traders are quietly taking the other side. **Crowd vs. Cash** pulls free public data from official filings, market venues, and news feeds into one clean dossier, so your AI assistant (Antigravity, Claude Code, Gemini CLI, Codex, or Cursor) can give you a grounded hype-vs.-reality check.

* **No paid subscriptions:** Core data sources are 100% free and require no API keys.
* **No black-box "buy/sell" scores:** You get real numbers, plain-English data-quality warnings, and zero made-up ratings.
* **Private and local:** Everything lives in a single database file on your machine.

> **Note:** Crowd vs. Cash is a research tool, not financial advice.

---

## What Can You Ask Your AI Assistant?

Once installed, just ask in plain English:

* *"Run a contrarian scan on **NVDA** — are insiders buying or selling while it's in the news?"*
* *"Scan my watchlist and show me which stocks have unusual attention or insider buying."*
* *"What's the current US macro mood on the Fed, inflation, and recession?"*

---

## What It Checks

For any US stock, `cvc` splits the facts into five buckets:

1. **Public Attention:** Wikipedia pageviews measured against the stock's own 90-day baseline, with automatic filters to strip out non-financial spikes.
2. **News, Velocity & Online Chatter:** Recent headlines (Yahoo Finance, Seeking Alpha, Google News, and optional Finnhub), deduplicated 90-day news velocity (`log-MAD z`, Poisson tail, catalyst classification), and Reddit/4chan mention rank (ApeWisdom), cleaned up so your AI can spot hype, panic, or sarcasm.
3. **Company Insiders (SEC Form 4):** What executives and directors are doing with their own money, separated into **discretionary open-market buys**, **pre-scheduled (`10b5-1`) sales**, and **other sales**, plus flags when multiple insiders move together.
4. **Short-Selling Activity (FINRA):** Daily off-exchange short-sale volume compared against the stock's 90-day history.
5. **Real-Money Prediction Markets:** Live odds and weekly shifts from **Polymarket** and **Kalshi** on events you link to a stock or macro theme.

It also pulls **revenue and EPS** directly from official SEC filings alongside recent **material announcements** (`8-K`, activist `13D`). For the broader market, `cvc macro` pairs Polymarket/Kalshi odds on rates, recession, inflation, labor, and growth with **CFTC COT** futures positioning and optional **FRED** series covering rates, credit, inflation, labor, financial conditions, and liquidity.

### Built-In Data Safety Checks

You shouldn't have to guess whether a number is trustworthy. Every section carries a status badge:

* **`ok`** — Enough history and clean data to interpret.
* **`thin`** — Too little history (e.g., a recent IPO); percentiles are hidden so you aren't misled.
* **`suspect`** — Something looks off (e.g., a broken Wikipedia link or IPO-day insider sales); the reason tells you why.
* **`missing`** — Unavailable or unconfigured (e.g., an unresolved SEC CIK or no linked prediction markets).

When you check the same stock again on a later date, `cvc` automatically highlights **what changed since your last scan**—and you can query stored daily changes offline anytime with `cvc diff` or `cvc scan --diff`.

---

## Quick Setup (3 Steps)

### Step 1: Install `cvc`

Make sure [Rust (`cargo`)](https://rustup.rs/) is installed, then run the installer script:

**Windows (PowerShell):**
```powershell
.\scripts\install.ps1
```

**macOS / Linux:**
```bash
./scripts/install.sh
```

> **Windows tip:** If the installer asks for a C compiler, install either [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) or MinGW + `rustup toolchain install stable-x86_64-pc-windows-gnu`, then run `cargo +stable-x86_64-pc-windows-gnu install --path .`.

### Step 2: Add Your Contact Email (Free & Required by SEC / Wikipedia)

The installer creates a config file at `~/.crowd-vs-cash/.env`. Open it and replace the placeholder email with your own—both the SEC and Wikipedia require a contact email in the `User-Agent` header for free public access:

```env
SEC_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"
WIKI_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"

# Optional (free tier at https://finnhub.io/register):
# Adds live stock quotes, Wall Street analyst ratings, and earnings dates/surprises.
# FINNHUB_API_KEY=""

# Optional (free key at https://fred.stlouisfed.org/docs/api/api_key.html):
# Adds rates, credit, inflation, labor, financial-conditions, and liquidity indicators to cvc macro.
# FRED_API_KEY=""
```

### Step 3: Try It Out

Run a quick check in your terminal, or jump straight into your AI assistant:

```powershell
cvc status              # Confirm your setup is healthy
cvc analyze NVDA        # Get a full plain-text summary for Nvidia
cvc watch add AAPL      # Add a stock to your personal watchlist
cvc scan                # Rank your watchlist by unusual activity
cvc macro               # Check US Fed / recession / inflation odds
```

---

## Connecting to Your AI Assistant

The installer automatically registers the plugin for **Antigravity**. For other AI tools:

| AI Tool | Setup Command |
|---|---|
| **Antigravity** | Automatic via install script (`~/.gemini/config/plugins/crowd-vs-cash`) |
| **Claude Code** | `claude plugin add "/path/to/crowd-vs-cash"` |
| **Gemini CLI** | `gemini extensions link "/path/to/crowd-vs-cash"` |
| **OpenAI Codex** | `codex mcp add crowd-vs-cash -- cvc mcp` |
| **Cursor** | Copy the entry from `mcp.json` into `~/.cursor/mcp.json` |

---

## CLI Reference

Every command below runs directly in your terminal. Research commands print readable text by default; pass `--json` for structured JSON output.

For scripting, `link`, `watch add`, and `watch remove` emit JSON when `stdout` is redirected, and human-readable text in an interactive terminal unless `--json` is passed. Set `NO_COLOR=1` to disable colors. CLI errors include recovery steps; set `CVC_LOG=debug` for technical diagnostics. MCP error payloads remain unchanged.

**Exit codes:** `0` success (including partial degradation when at least one source or cached baseline is usable), `1` general/validation/symbol-lookup error, `2` CLI usage error or local SQLite write failure on `cvc sync`, `3` total upstream failure with no cached baseline on `cvc analyze` / `cvc macro`.

CLI news sections (in `analyze` and `macro`) share one deduplicated format: `[H01] YYYY-MM-DD [Publisher] <Clean Headline>` (using `unknown-date` when undated and displaying publisher-only tags), pulling directly from Yahoo Finance, Seeking Alpha, Google News, and Finnhub (when configured).

### Command Overview

| Command | Purpose |
|---|---|
| `cvc analyze <SYMBOL>` | Fetch and display a full contrarian dossier for a US stock |
| `cvc scan` | Rank all cached watchlist tickers by an objective metric (optional `--diff` triage) |
| `cvc diff <SYMBOL>` | Compare a ticker's latest stored daily snapshot against a prior baseline offline |
| `cvc macro` | View US macro prediction-market odds, CFTC COT positioning, FRED indicators, and macro headlines |
| `cvc watch <add\|remove\|list>` | Manage tickers in your local SQLite watchlist |
| `cvc search-markets <QUERY>` | Search live Polymarket and Kalshi prediction markets |
| `cvc link <SYMBOL> ...` | Attach a Polymarket or Kalshi contract to a ticker |
| `cvc unlink <SYMBOL> <CONTRACT_ID>` | Remove a linked contract from a ticker |
| `cvc sync [SYMBOLS...]` | Batch-refresh cached data for your watchlist (or specific symbols) |
| `cvc status` | Inspect the local DB path, cache stats, and configured headers/keys offline |
| `cvc mcp` | Start the stdio MCP server for AI assistants |

### Client Manifests

Each manifest points to the same local `cvc mcp` stdio command and exists only to match each client's expected filename and schema:

| File | Required By |
|---|---|
| `.mcp.json` | Claude Code project-level MCP auto-discovery |
| `mcp.json` | Antigravity / agent-plugins.org (`$schema`) and Cursor (`~/.cursor/mcp.json`) |
| `plugin.json` | Antigravity / agent-plugins.org plugin metadata |
| `.claude-plugin/plugin.json` | Claude Code plugin registry (`claude plugin add`) |
| `gemini-extension.json` | Gemini CLI extension (`gemini extensions link`) |

---

### Stock & Macro Research

#### `cvc analyze <SYMBOL>`
Builds a factual dossier for a US stock: quote, valuation multiples, analyst ratings, EPS revisions, earnings surprises, SEC XBRL actuals, Wikipedia attention, news velocity, ApeWisdom retail chatter, FINRA short volume, SEC Form 4 insider buckets, linked prediction markets, recent SEC filings, headlines, and changes since your last scan. Filings, headlines, and linked markets include original source URLs in `--json` output, and in human-readable output when `--urls` is passed. Note that FINRA figures measure daily short-volume share, not short interest.

* `--refresh` — Bypass the local cache and fetch fresh data from upstream sources.
* `--urls` / `--no-urls` — Show or omit source URLs in human-readable output (omitted by default).
* `--json` — Print the structured JSON report (`cvc.ticker_dossier`).

```bash
cvc analyze NVDA
cvc analyze NVDA --urls
cvc analyze NVDA --refresh
cvc analyze NVDA --json
```

#### `cvc scan`
Ranks all cached watchlist tickers in a compact table showing active empirical flags, Wikipedia/news/short percentiles, 90-day discretionary insider buys, analyst buy %, and trailing P/E.

* `--sort-by <METRIC>` — Sort order (default: `flag_count`; alias `flag-count`). Also supports: `wiki_pct_desc`, `news_vel_desc`, `short_pct_desc`, `insider_buys_desc`, `odds_move_desc`, `analyst_buy_desc`, `analyst_buy_asc`, `pe_asc`, `fcf_yield_desc`.
* `--limit <N>` — Maximum number of rows, from 1 to 100 (default: `25`).
* `--diff` — Print stored daily snapshot changes before the scan table (with `--json`, outputs `{"scan": [...], "diff": [...]}`).
* `--since <BASELINE>` — Baseline for `--diff`: `last` (default), `7d`, `30d` (or `<N>d`), or `YYYY-MM-DD`. Requires `--diff`.
* `--json` — Output the ranked rows (or `{scan, diff}` with `--diff`) as JSON.

```bash
cvc scan
cvc scan --diff --since 7d
cvc scan --sort-by insider_buys_desc --limit 10
cvc scan --sort-by flag-count --json
```

#### `cvc diff <SYMBOL>`
Compares a stock's latest stored daily snapshot against an earlier baseline completely offline (read-only, no network calls). Surfaces added or cleared empirical flags, new Form 4 / 10-Q / 10-K filings, and thresholded valuation, insider, attention z-score, or prediction-market moves (`actionable`, `minor`, or `unchanged`).

* `--since <BASELINE>` — Comparison baseline: `last` (default), `7d`, `30d` (or `<N>d`), or `YYYY-MM-DD`.
* `--json` — Print the structured snapshot diff report as JSON.

```bash
cvc diff NVDA
cvc diff NVDA --since 7d
cvc diff NVDA --since 2026-01-01 --json
```

#### `cvc macro`
Displays high-volume US macro probabilities from Polymarket and Kalshi alongside CFTC Commitment of Traders (COT) speculative positioning (net contracts, % of open interest, 4-week change, and 52-week percentile), macro headlines (Google News and Seeking Alpha market news), and regime synthesis. With `FRED_API_KEY` configured, it also shows nine rates, credit, inflation, labor, financial-conditions, and liquidity series with recent changes and 52-week percentiles; without the key, FRED is skipped with a non-fatal warning.

* `--refresh` — Force a fresh fetch instead of reading from cache.
* `--diff <WINDOW>` — Compare against a previous snapshot: `7d` or `30d`.
* `--section <SECTION>` — Show only one section: `odds`, `cot`, `fred`, `news`, or `flags`.
* `--compact` — Show only the Regime/Divergence Banner and extreme flags.
* `--urls` / `--no-urls` — Show or omit prediction-market URLs in human-readable output (omitted by default).
* `--json` — Output the full macro report as JSON.

```bash
cvc macro
cvc macro --refresh
cvc macro --json
```

---

### Watchlist & Prediction Markets

#### `cvc watch <add|remove|list>`
Manages the tickers stored in your local SQLite database.

* `cvc watch add <SYMBOL> [--wiki-slug <SLUG>] [--json]` — Add or update a ticker. Use `--wiki-slug` to override Wikipedia auto-matching when a company's page title is ambiguous.
* `cvc watch remove <SYMBOL> [--yes] [--json]` — Permanently remove a ticker along with its local metrics, retail chatter, EPS estimate snapshots, dossier history, market links, and snapshots. Interactive terminals ask for confirmation; `--yes` skips it, and `--json` never prompts.
* `cvc watch list [--json]` — List all tracked tickers with their SEC CIK and Wikipedia slug.

```bash
cvc watch add ANT --wiki-slug Anthropic
cvc watch list
cvc watch remove ANT
cvc watch remove ANT --yes
```

#### `cvc search-markets <QUERY>`
Searches live prediction markets on Polymarket and Kalshi for contract IDs, current `YES` probabilities, and objective market signals (24h volume, 24h probability move, wide bid/ask spread warnings, days to close, and omitted sibling contract counts), with event deduplication, sorting, and filtering.

* `--venue <VENUE>` — Filter by venue: `all`, `polymarket`, or `kalshi` (default: `all`).
* `--limit <N>` — Maximum results, from 1 to 30 (default: `10`).
* `--sort <FIELD>` — Sort order: `volume` (default), `volume-24h`, `price-change-24h`, or `close-time`.
* `--max-per-event <N>` — Maximum contracts shown per event, at least 1 (default: `1`).
* `--extreme <PROBABILITY>` — Keep probabilities within this distance of `0` or `1` (`0`–`0.5`).
* `--min-move-24h <PROBABILITY>` — Minimum absolute 24-hour probability move (for example `0.05`).
* `--max-days <DAYS>` — Maximum days until contract close.
* `--min-volume <AMOUNT>` — Minimum lifetime volume.
* `--min-volume-24h <AMOUNT>` — Minimum 24-hour volume.
* `--max-spread <PROBABILITY>` — Maximum YES bid/ask spread (`0`–`1`, for example `0.05`).
* `--no-cache` — Bypass cached search responses (60s TTL for 24h sorts, 10m otherwise).
* `--urls` / `--no-urls` — Show or omit market URLs in human-readable output (omitted by default).
* `--json` — Output markets and any source warnings as JSON.

```bash
cvc search-markets "Fed"
cvc search-markets "Nvidia" --venue polymarket --limit 5
cvc search-markets "Fed rate cut" --sort price-change-24h --min-volume-24h 5000 --max-spread 0.05
```

#### `cvc link <SYMBOL> <CONTRACT_ID>`
Links a Polymarket or Kalshi contract to a stock so it appears in future `cvc analyze` reports. Venue and market title are resolved automatically from `<CONTRACT_ID>`, and the initial quote is fetched before saving; if that fails, nothing is saved and you can retry `cvc link`. Once saved, future refresh failures keep the link and its cached snapshots intact—run `cvc analyze <SYMBOL> --refresh` to retry.

* `--relation <RELATION>` — How the contract relates to the stock: `bullish`, `bearish`, or `macro` (default: `macro`).
* `--json` — Output `link`, `initial_snapshot`, and `source_errors`.

```bash
cvc link NVDA <CONTRACT_ID> --relation bullish
```

#### `cvc unlink <SYMBOL> <CONTRACT_ID>`
Deactivates a previously linked contract so it no longer appears in `cvc analyze` or `cvc sync` reports. Runs completely offline—the link is matched by symbol and contract ID, and cached snapshots are kept. Exits with an error message when no active link matches.

* `--json` — Output the unlinked contract record as JSON on success (exits non-zero when no active link matches).

```bash
cvc unlink NVDA <CONTRACT_ID>
```

---

### Maintenance & Integration

#### `cvc sync [SYMBOLS...]`
Batch-refreshes cached data and captures today's daily snapshot (including linked prediction-market quotes) for all tracked watchlist tickers—or only the symbols you specify—making it ideal for daily cron jobs feeding `cvc diff` and `cvc scan --diff`. Note that passing an untracked symbol permanently adds it to your watchlist; run `cvc watch remove <SYMBOL>` afterwards if you only wanted a one-off refresh.

* `[SYMBOLS...]` — Optional list of ticker symbols to sync (omit to sync the entire watchlist).
* `--json` — Output the unchanged sync summary as JSON.

Human output clearly distinguishes a clean update from one with source warnings, and cached values are kept after non-fatal source failures. `cvc sync` respects cache TTLs (use `analyze --refresh` or `macro --refresh` to bypass them) and prunes expired HTTP cache entries and EPS estimate snapshots older than 120 days.

```bash
cvc sync
cvc sync NVDA AAPL MSFT
cvc sync --json
```

#### `cvc status`
Prints your local SQLite database path, tracked ticker count, active/total cache entries, whether custom SEC/Wikipedia User-Agents are set, and which optional sources are active. Runs completely offline with **no network calls**—it inspects local storage and configuration without testing upstream connectivity.

* `--json` — Output status details as JSON.

```bash
cvc status
cvc status --json
```

#### `cvc mcp`
Runs `cvc` as a Model Context Protocol (MCP) server over `stdio` for AI assistants. Logs go to `stderr` (controlled via `CVC_LOG`, defaulting to `warn`) so `stdout` stays clean JSON-RPC.

```bash
cvc mcp
```

### Environment Variables

All configuration variables can be set in your shell environment or in `~/.crowd-vs-cash/.env` (or `$CVC_DATA_DIR/.env`):

| Variable | Default | Purpose |
|---|---|---|
| `SEC_USER_AGENT` | Built-in fallback | Contact header required by SEC EDGAR (`Name/Ver (you@domain)`) |
| `WIKI_USER_AGENT` | Built-in fallback | Contact header recommended for Wikipedia Wikimedia API requests |
| `FINNHUB_API_KEY` | Unset | Optional Finnhub API key for quotes, multiples, ratings, and earnings |
| `FRED_API_KEY` | Unset | Optional FRED API key for real-economy macro series in `cvc macro` |
| `CVC_DATA_DIR` | `~/.crowd-vs-cash` | Directory holding `.env` and default `data.db` |
| `CVC_DB_PATH` | `$CVC_DATA_DIR/data.db` | Override path to the local SQLite WAL database |
| `CVC_MAX_CACHE_AGE_HOURS` | `24` | Market/macro cache freshness TTL in hours (`0` forces immediate stale status; invalid/negative values warn and fall back to default) |
| `CVC_MAX_SEC_CACHE_AGE_HOURS` | `168` | SEC EDGAR cache freshness TTL in hours (`0` forces immediate stale status; invalid/negative values warn and fall back to default) |
| `CVC_LOG` | `warn` | `tracing` log filter for stderr diagnostics (e.g., `debug`) |
| `CVC_NO_BANNER` | Unset | Set to `1` to suppress the boot banner on interactive `cvc` / `cvc --help` |
| `NO_COLOR` | Unset | Set to `1` (or any non-empty value) to disable ANSI colors everywhere |
| `CLICOLOR` / `CLICOLOR_FORCE` | Unset | Standard color toggles (`NO_COLOR` always takes precedence) |
| `COLUMNS` | `116` | Override terminal layout width (clamped to `40..=116`) |

---

<details>
<summary><strong>For Developers: Architecture &amp; Schema Overview</strong></summary>

![Crowd vs. Cash architecture](cvc_architecture.png)

* **Single deterministic Rust binary (`cvc`)** acting as both a CLI (`clap`) and a stdio MCP server (`rmcp`, 5 offline-first tools: `scan_watchlist`, `get_dossier`, `get_filing_diff`, `get_macro_regime`, and `sync_ticker`, logs on `stderr`).
* **Local SQLite WAL database** (`~/.crowd-vs-cash/data.db`) with `STRICT` tables, TTL HTTP cache (including FINRA holiday negative caching), Finnhub API quota ledger, and `ticker_snapshots` (content-hashed daily snapshots for `changes_since_last_scan`, `cvc diff`, and `cvc scan --diff`).
* **LLM-friendly schema (`cvc.ticker_dossier`)** with `#[schemars(description = ...)]` on every field, sample-guarded nullable percentiles on a unified `0..100` scale, valuation multiples & 5y percentiles, 90-day deduplicated news velocity, ApeWisdom retail chatter, issuer-verified Form 4 buckets (`10%-owner` & `10b5-1` separated), columnar `CompactTable` arrays (`columns` + `rows`), and a final `untrusted_text` block with `H#` IDs stripped of HTML and URLs.
* **Agent guidance files:** `skills/expectations-audit/SKILL.md` (equity/watchlist expectations audit workflow), `skills/macro-regime/SKILL.md` (US macro regime diagnostic workflow), and `rules/AGENTS.md` (data-integrity guardrails & Markdown report persistence to `docs/YYYY-MM-DD/<report-slug>.md`).

</details>