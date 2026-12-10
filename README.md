# Crowd vs. Cash (`cvc`)

<p align="center">
  <b>English</b> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.zh-TW.md">繁體中文</a>
</p>

![Crowd vs. Cash banner](cvc_banner.jpg)

**Audit market narratives against real-money positioning and SEC filing forensics, right inside your AI assistant.**

When a stock is all over the headlines, the hardest question isn't what the story is—it's what is already priced in, and what the people with skin in the game are actually doing. **Crowd vs. Cash** pulls free public data from SEC filings, prediction markets, futures reports, and news feeds onto your machine, runs deterministic accounting and positioning checks, and hands your AI assistant (Antigravity, Claude Code, Gemini CLI, Codex, or Cursor) a clean, citation-backed dossier.

* **No data subscriptions:** Core sources (SEC EDGAR, FINRA, CFTC, US Treasury, Polymarket, Kalshi, Wikipedia, news feeds) are 100% free and need no API keys.
* **No black-box "buy/sell" scores:** Hard capital commitment stays strictly separate from soft crowd chatter. You get real numbers, 40 rule-based empirical flags, plain-English data-quality warnings, and zero synthetic ratings.
* **Local and private:** Your watchlist and research cache live on your own machine. Once synced, every scan, filing diff, and dossier query runs instantaneously offline.

> **Note:** Crowd vs. Cash is an empirical research tool, not financial advice.

---

## What Can You Ask Your AI Assistant?

Once set up, ask the kinds of second-level questions you'd ask an analyst:

* *"Run an expectations audit on **NVDA** — what FCF growth is priced in at current multiples, and are officers buying or selling on the open market?"*
* *"Scan my watchlist for neglected compounders with clean accruals, or value traps flashing SBC dilution and risk-factor hardening."*
* *"Walk me through the US macro regime: how do Fed rate-cut odds line up against CFTC futures positioning, Sahm labor trends, and net liquidity?"*

---

## What It Audits

For any US stock, `cvc` separates **what people are talking about** from **where cash and accounting reality sit**:

1. **Accounting Forensics & Implied Expectations (SEC XBRL & 10-K/10-Q Diffs):**
   * **Earnings quality & cash conversion:** Sloan accruals, Beneish M-Score manipulation checks, 9-point Piotroski F-Score, working-capital divergence (receivables or inventory outgrowing sales/COGS), and ROIC / incremental ROIIC.
   * **Capital allocation & balance sheet:** Stock-based compensation (SBC) burn vs. operating cash flow, 5-year share dilution & "buyback mirages" (gross buybacks masked by heavier SBC issuance), uncovered dividends, and debt refinancing cliffs.
   * **Sector-aware gating:** Automatically recognizes banks/insurers and REITs from SIC codes so it never forces general-corporate FCF or Beneish formulas onto financial balance sheets.
   * **Reverse DCF & filing language shifts:** Solves for the 10-year growth implied by the current stock price (at 10% and 12% hurdle rates) and diffs consecutive 10-K/10-Q risk sections to catch "modal hardening"—where boilerplate *"may or could"* quietly turns into *"has experienced."*
2. **Executive Skin in the Game (SEC Form 4):** Separates **discretionary open-market purchases** by officers and directors from **pre-scheduled `10b5-1` plan sales**, tax/option exercises, and `10%`-owner blocks—and flags 90-day cluster buying or selling when multiple insiders move together.
3. **Short Activity (FINRA):** Tracks off-exchange short-volume positioning against the stock's own trading baseline (requiring at least 20 trading days before flagging top- or bottom-decile extremes).
4. **Real-Money Event Odds (Polymarket & Kalshi):** Live probabilities, bid/ask spread checks, and weekly odds shifts on contracts you link to a company or macro catalyst.
5. **Crowd & Media Heat (Wikipedia, News Velocity & ApeWisdom):** Measures 7-day Wikipedia pageviews against a 90-day baseline (filtering out obituaries and non-financial viral spikes), tracks 90-day headline velocity for statistically unusual surges, and checks Reddit/4chan retail mention ranks.

It also surfaces recent **material SEC filings** (`8-K`, activist `13D`, Form 144). At the macro level, `cvc macro` lines up Polymarket/Kalshi probabilities on rates, recession, and inflation against **CFTC COT** futures positioning (flagging ≥15 percentage-point speculative splits), **US Treasury** yields/ACM term premiums, and **28 FRED economic series** covering credit spreads, Sahm Rule labor shifts, financial conditions (NFCI), and Fed/TGA net liquidity.

### Built-In Data Guardrails

Every section carries a clear data-quality badge so thin or messy data never masquerades as a signal:

* **`ok`** — Sufficient history and clean upstream data.
* **`thin`** — Too little history (e.g., a recent IPO or fewer than 30 days of headlines); percentiles stay hidden rather than guessing from a tiny sample.
* **`suspect`** — Anomalous data (e.g., an ambiguous Wikipedia page match or IPO-day insider sales), with a plain-English explanation.
* **`missing`** — Unconfigured or unavailable (e.g., no linked prediction markets or missing SEC tags).

Whenever you revisit a stock, `cvc` highlights **what changed since your last check**—and `cvc diff` or `cvc scan --diff` lets you audit changes over the last day, week, or month completely offline.

---

## Quick Setup (3 Steps)

### Step 1: Install `cvc`

Install [Rust (`cargo`)](https://rustup.rs/) if you don't have it, then run the installer:

**Windows (PowerShell):**
```powershell
.\scripts\install.ps1
```

**macOS / Linux:**
```bash
./scripts/install.sh
```

> **Windows tip:** If prompted for a C compiler, install [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) (or MinGW with `rustup toolchain install stable-x86_64-pc-windows-gnu` and `cargo +stable-x86_64-pc-windows-gnu install --path .`).

### Step 2: Add Your Contact Email (Free, Required by SEC EDGAR)

Open `~/.crowd-vs-cash/.env` (created by the installer) and replace the placeholder email with your own. Both SEC EDGAR and Wikimedia require a real contact header for free public access:

```env
SEC_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"
WIKI_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"

# Optional (free key at https://finnhub.io/register):
# Adds live quotes, valuation multiples, Wall Street consensus ratings, and earnings surprises.
# FINNHUB_API_KEY=""

# Optional (free key at https://fred.stlouisfed.org/docs/api/api_key.html):
# Unlocks 28 credit, inflation, Sahm labor, financial-conditions, and net-liquidity series in cvc macro.
# FRED_API_KEY=""
```

### Step 3: Build Your Watchlist & Run Your First Audit

```powershell
cvc status              # Verify your setup and API keys
cvc add NVDA AAPL MSFT  # Add tickers to your watchlist
cvc sync                # Pull SEC filings, positioning, and macro data
cvc analyze NVDA        # Read the full forensic & positioning dossier
cvc scan --diff         # Rank your watchlist by active red/green flags and recent shifts
cvc briefing            # Get a morning summary of watchlist moves + macro regime
cvc macro               # Check Fed/recession odds, CFTC futures, and net liquidity
```

---

## Connecting to Your AI Assistant

The installer automatically wires up **Antigravity**. For other assistants:

| AI Tool | Setup Command |
|---|---|
| **Antigravity** | Automatic via install script (`~/.gemini/config/plugins/crowd-vs-cash`) |
| **Claude Code** | `claude plugin add "/path/to/crowd-vs-cash"` |
| **Gemini CLI** | `gemini extensions link "/path/to/crowd-vs-cash"` |
| **OpenAI Codex** | `codex mcp add crowd-vs-cash -- cvc mcp` |
| **Cursor** | Copy the entry from `mcp.json` into `~/.cursor/mcp.json` |

---

## CLI Command Guide

All commands print clean terminal tables and summaries by default; pass `--json` to any command for structured JSON.

### Everyday Workflow Overview (15 Commands)

| Command | Purpose |
|---|---|
| `cvc sync [SYMBOLS...]` | Refresh filings, market data, and macro series from upstream sources |
| `cvc analyze <SYMBOL>` | Full stock dossier: forensics, reverse DCF, insiders, short flow, crowd heat, and regime |
| `cvc scan` | Rank watchlist stocks by active flags, insider buying, short activity, P/E, or FCF yield |
| `cvc diff <SYMBOL>` | Compare a stock's latest snapshot against a prior date offline |
| `cvc briefing` | Consolidated morning briefing across your watchlist and the US macro backdrop |
| `cvc macro` | US macro dashboard: Polymarket/Kalshi odds, CFTC COT futures, Treasury & FRED series |
| `cvc add <SYMBOL>` | Add a ticker to your watchlist (shortcut for `cvc watch add`) |
| `cvc remove <SYMBOL>` | Remove a ticker and its cached history (shortcut for `cvc watch remove`) |
| `cvc list` | List tracked watchlist tickers (shortcut for `cvc watch list`) |
| `cvc watch <add\|remove\|list>` | Full watchlist management command group |
| `cvc search-markets <QUERY>` | Search live Polymarket and Kalshi contracts by topic, volume, spread, or 24h move |
| `cvc link <SYMBOL> <CONTRACT_ID>` | Pin a Polymarket or Kalshi contract to a stock's dossier |
| `cvc unlink <SYMBOL> <CONTRACT_ID>` | Unpin a linked prediction-market contract from a stock |
| `cvc status` | Check local data health, source sync status, and configured keys offline |
| `cvc mcp` | Start the MCP server (invoked automatically by your AI assistant) |

---

### Stock & Macro Research

#### `cvc analyze <SYMBOL>`
Prints the complete research dossier for a US stock: quote and valuation multiples, reverse-DCF implied expectations, 15 sector-gated XBRL accounting checks, 10-K/10-Q risk-language hardening, analyst crowding, EPS estimate revisions, earnings surprises, Form 4 insider buckets, FINRA short percentile, Wikipedia/news/ApeWisdom attention, linked prediction markets, acute SEC filings (`8-K`/`13D`), contrarian regime classification (e.g., *Neglect* vs. *Crowded Value Trap*), and changes since your last check.

* `--refresh` — Fetch fresh data from upstream before assembling the report.
* `--urls` / `--no-urls` — Show or hide direct EDGAR, news, and market URLs in text output (hidden by default; always included in `--json`).
* `--json` — Output structured JSON.

```bash
cvc analyze NVDA
cvc analyze NVDA --urls
cvc analyze NVDA --refresh
```

#### `cvc scan`
Screens and ranks your watchlist in one compact table showing active empirical flags, contrarian regime/stance, attention & short percentiles, 90-day discretionary insider buys, analyst buy %, and trailing P/E or FCF yield.

* `--sort-by <METRIC>` — `flag_count` (default; alias `flag-count`), `insider_buys_desc`, `fcf_yield_desc`, `pe_asc`, `short_pct_desc`, `wiki_pct_desc`, `news_vel_desc`, `odds_move_desc`, `analyst_buy_desc`, `analyst_buy_asc`.
* `--limit <N>` — Rows to display, `1`–`100` (default: `25`).
* `--diff` — Prepend a triage summary of what changed across your watchlist since `--since`.
* `--since <BASELINE>` — Comparison window for `--diff`: `last` (default), `7d`, `30d` (or `<N>d`), or `YYYY-MM-DD`.

```bash
cvc scan
cvc scan --diff --since 7d
cvc scan --sort-by insider_buys_desc --limit 10
cvc scan --sort-by fcf_yield_desc
```

#### `cvc diff <SYMBOL>`
Shows exactly what changed on a single stock since an earlier snapshot—newly triggered or cleared accounting/positioning flags, new Form 4 / 10-Q / 10-K filings, risk-factor language shifts, and material moves in valuation, insider net flow, attention, or linked odds (`actionable`, `minor`, or `unchanged`). Runs 100% offline.

* `--since <BASELINE>` — `last` (default), `7d`, `30d` (or `<N>d`), or `YYYY-MM-DD`.

```bash
cvc diff NVDA
cvc diff NVDA --since 30d
```

#### `cvc briefing`
Generates a single-screen morning briefing combining notable watchlist regime shifts, fresh forensic or insider flags, acute SEC filings, and prediction-market swings with the current US macro read.

```bash
cvc briefing
```

#### `cvc macro`
Lines up real-money Polymarket and Kalshi macro odds alongside CFTC Commitment of Traders (COT) speculative futures positioning (net contracts, % of open interest, 4-week delta, 52-week percentile, and ≥15 pp split alerts), US Treasury ACM yields, macro headlines, and regime flags. With `FRED_API_KEY` set, adds 28 economic series across rates, credit spreads, inflation, Sahm Rule labor trends, NFCI financial conditions, and net liquidity.

* `--refresh` — Pull fresh macro data before rendering.
* `--diff <WINDOW>` — Compare against `7d` or `30d` ago.
* `--section <SECTION>` — Isolate one view: `odds`, `cot`, `fred`, `news`, or `flags`.
* `--compact` — Print only the Regime/Divergence Banner and extreme alerts.
* `--urls` / `--no-urls` — Show or hide prediction-market URLs.

```bash
cvc macro
cvc macro --compact
cvc macro --diff 7d --section fred
```

---

### Watchlist & Prediction Markets

#### `cvc add`, `cvc remove`, `cvc list` (or `cvc watch <add|remove|list>`)
Manage the stocks you track.

* `cvc add <SYMBOL> [--wiki-slug <SLUG>]` — Track a stock. Pass `--wiki-slug` if a company's name collides with a common word on Wikipedia (e.g., `--wiki-slug Apple_Inc.`).
* `cvc remove <SYMBOL> [--yes]` — Remove a stock and purge its cached history (`--yes` skips the confirmation prompt).
* `cvc list` — Show all tracked tickers with their resolved SEC CIK and Wikipedia page.

```bash
cvc add AAPL --wiki-slug Apple_Inc.
cvc list
cvc remove AAPL --yes
```

#### `cvc search-markets <QUERY>`
Find live Polymarket and Kalshi contracts to see how real money is pricing specific catalysts (earnings, product launches, regulatory rulings, Fed meetings). Displays contract IDs, `YES` probabilities, 24h volume, 24h odds moves, wide-spread warnings, and days to expiration.

* `--venue <VENUE>` — `all` (default), `polymarket`, or `kalshi`.
* `--sort <FIELD>` — `volume` (default), `volume-24h`, `price-change-24h`, or `close-time`.
* `--limit <N>` — `1`–`30` (default: `10`).
* `--max-per-event <N>` — Cap sibling contracts shown per event (default: `1`).
* `--min-move-24h <PROB>` / `--extreme <PROB>` / `--max-spread <PROB>` — Filter by 24h odds shift (e.g., `0.05`), tail probabilities (`0`–`0.5`), or tight bid/ask spreads (e.g., `0.05`).
* `--min-volume <AMT>` / `--min-volume-24h <AMT>` / `--max-days <DAYS>` — Filter by liquidity and time horizon.
* `--no-cache` / `--urls` — Force live search or display direct market links.

```bash
cvc search-markets "Nvidia" --venue polymarket --limit 5
cvc search-markets "Fed rate cut" --sort price-change-24h --min-volume-24h 5000 --max-spread 0.05
```

#### `cvc link <SYMBOL> <CONTRACT_ID>` & `cvc unlink <SYMBOL> <CONTRACT_ID>`
Attach a prediction-market contract to a stock so its odds track automatically inside `cvc analyze`, `cvc sync`, and `cvc briefing`.

* `--relation <RELATION>` (on `link`) — Tag whether a `YES` outcome is `bullish`, `bearish`, or `macro` (default) for the stock.

```bash
cvc link NVDA <CONTRACT_ID> --relation bullish
cvc unlink NVDA <CONTRACT_ID>
```

#### `cvc sync [SYMBOLS...]` & `cvc status`
* `cvc sync [SYMBOLS...]` — Refreshes your entire watchlist and macro backdrop (or just the tickers you list) and records today's snapshot for future `diff` comparisons. Ideal for a daily scheduled task before market open. *(Tip: syncing an untracked ticker adds it to your watchlist; run `cvc remove <SYMBOL>` afterwards if you only wanted a one-off look.)*
* `cvc status` — Offline health check showing your data file location, tracked ticker count, last successful sync per data source, and active API keys.

---

<details>
<summary><strong>Technical Reference: Architecture, Storage, Thresholds &amp; Configuration</strong></summary>

### 1. Six-Layer Offline-First Architecture
`cvc` is a single Rust 2024 binary compiled with `unsafe_code = "forbid"`, `unwrap_used = "deny"`, and `expect_used = "deny"`. One library core serves both the `clap` CLI and the `rmcp` 3.12 stdio MCP server:

* **L0 · Upstream Adapters (`src/sources/`):** 11 adapters (`edgar`, `finnhub`, `finra`, `fred`, `treasury`, `cftc`, `kalshi`, `polymarket`, `apewisdom`, `social` RSS, `wikipedia`) over `reqwest` (`rustls` + `gzip`) with per-host `governor` rate limiters and shared HTML/Unicode text normalization.
* **L1 · Sync & Resilience Engine (`src/service/sync/`):** The **only** layer permitted to open network sockets. Syncs up to 4 tickers concurrently (`SYNC_TICKER_CONCURRENCY = 4`) across two isolation lanes:
  * **Core Lane (90s deadline, never circuit-broken):** SEC EDGAR (submissions, filings, XBRL `companyfacts`, Form 4), FINRA, FRED, US Treasury, CFTC COT, Finnhub calendar.
  * **Crowd Lane (25s deadline, circuit-breaker eligible):** ApeWisdom, RSS/social, Wikipedia, Kalshi, Polymarket. Opens after `CIRCUIT_OPEN_THRESHOLD = 2` consecutive failures and falls back cleanly to last-good rows in SQLite.
  * **Deterministic retries:** Up to 2 retries on HTTP `429`/`5xx` only, using `blake3`-derived jitter. Outcomes are classified into `Timeout`, `RateLimited`, `UpstreamHttpError`, `SchemaOrParseError`, `NetworkError`, `CircuitOpen`, or `Other`.
* **L2 · Local SQLite Storage (`src/db/`):** Bundled `rusqlite` running `journal_mode = WAL`, `synchronous = NORMAL`, `foreign_keys = ON`, and `busy_timeout = 5000` ms across **24 persistent tables** (`migrations/0001_initial.sql` + `0002_high_precision_monitor.sql`), including:
  * `sec_xbrl_quarters` (51 columns including leases, SBC, debt maturity inputs, and per-metric `fact_provenance_json` linking every number back to its exact EDGAR accession, form, filing date, and XBRL concept).
  * `insider_transactions_v2` (`10b5-1` tri-state `true`/`false`/`unknown`, corporate insider vs. `10%` owner, direct/indirect ownership, pre/post share counts, amendments, reporting-owner CIK).
  * `edgar_filing_text_diffs`, `sec_acute_events`, `form_144_filings`, `text_evidence`.
  * `macro_series_observations`, `macro_release_calendar`, `cftc_cot_reports`, `prediction_snapshots` (cross-venue Kalshi + Polymarket).
  * `raw_http_cache` (`blake3` request→response fingerprinting), `api_quota_ledger`, and `source_sync_health`.
* **L3 · Pure Statistical & Forensic Engines (`src/stats/`, zero I/O):** Pure functions over database records.
* **L4 · Assembly & Freshness Gates (`src/service/dossier.rs`, `markets.rs`):** Enforces market/SEC staleness gates, computes regimes, and caps summary payloads.
* **L5 · Dual Interface Plane (`src/cli.rs`, `src/cli_output/`, `src/mcp.rs`, `skills/`):** Terminal/Markdown/HTML renderers, stdio JSON-RPC server, and agent workflows (`skills/expectations-audit/SKILL.md`, `skills/macro-regime/SKILL.md`, `rules/AGENTS.md`).

### 2. Exact Forensic & Statistical Rules
Issuer gating maps SIC `6000–6499` → `BankOrInsurer`, `6798` → `Reit`, and all others → `GeneralCorporate`. Inapplicable metrics return structural `NotApplicable`; missing XBRL tags return `Unavailable { missing_inputs }`.

| Engine / Signal | Deterministic Rule & Thresholds |
|---|---|
| **Sloan Accruals** | `(net_income − ocf) / avg_total_assets` · `≥ 0.10` High · `≥ 0.05` Elevated · `< 0.05` Normal |
| **Beneish M-Score** | 8-variable model (`GeneralCorporate` only) · `> −1.49` ManipulationWindow · `> −1.78` GreyZone · `≤ −1.78` Clean |
| **Piotroski F-Score** | 9 binary signals; flagged weak when `score ≤ 3` under full or pessimistic input availability |
| **SBC & Dilution** | `HighSbcBurn` when `sbc_ttm / ocf_ttm ≥ 50%` OR `sbc_ttm / revenue ≥ 15%`; 5-yr diluted share CAGR bands (`shrinking` ≤ 0%, `chronic_dilution` at sustained high issuance) |
| **Buyback Mirage** | `gross_buybacks > 0` AND (`diluted_shares_yoy_delta ≥ 0` OR `sbc_ttm ≥ 0.75 × gross_buybacks`) |
| **Uncovered Payout** | `cash_dividends > 0` AND (`adj_fcf ≤ 0` OR `dividends > adj_fcf`); REITs substitute FFO proxy |
| **Refinancing Cliff** | Trailing interest coverage `≥ 2.5×` degrading to pro-forma `< 1.75×`, OR refinancing consumes `> 25%` of FCF (skipped when net cash ≥ total debt) |
| **ROIC / ROIIC** | `NOPAT = EBIT × (1 − 0.21)` (ASC 842 operating leases excluded from invested capital to match GAAP EBIT) |
| **Reverse DCF** | 10-year projection across `[10%, 12%]` hurdle grid; terminal `12×` / `18×` exit multiples and `2.5%` Gordon growth |
| **10-K/10-Q Text Diffs** | Detects risk-section modal hardening (*"may/could"* → *"has/experienced"*); `priority_score = top + 10×modal_hardening + 5×risk_keywords` |
| **News Velocity** | Poisson tail p-value + `log-MAD` robust z-score over deduplicated `[H#]` headline stream (`≥ 30` days sample, token cluster `≥ 3`) |
| **FINRA Short Flow** | Percentile `≥ 90` TopDecile · `≤ 10` BottomDecile (`FINRA_MIN_SAMPLE_DAYS = 20`) |
| **Wikipedia Attention** | 90-day percentile `≥ 90` OR `7d / 90d_median ≥ 1.75×` (suppressed on Obituary/Cultural non-financial contexts) |
| **Analyst & COT Crowding** | Analyst buy share `≥ 85%` crowded-bull / `≤ 25%` crowded-bear · CFTC COT split `≥ 15.0 pp` within `21` days |
| **Contrarian Regimes** | **40 `EmpiricalFlag` variants** recomputed on read → **7 `ContrarianRegime` states** (e.g., compressed valuation + muted retail + intact forensics → `Neglect`; compressed valuation + elevated retail + disconfirmation → `CrowdedValueTrap`) and **3 stances** |

### 3. Cache TTLs & Macro Staleness Gates
* **Upstream cache TTLs:** Polymarket (`60s` on 24h sorts, `10m` search, `15m` quote) · Wikipedia opensearch (`7d`) · Macro prediction odds (`7d`) · FINRA (`30d`, with holiday negative caching) · Macro release calendar (`30d`) · EPS estimate snapshots pruned after `120d`.
* **FRED per-series staleness gates:** `14d` default · `28d` for weekly/balance-sheet series (`ICSA`, `CCSA`, `NFCI`, `WALCL`, `WTREGEN`, `DERIVED_NET_LIQUIDITY`) · `75d` for `SAHMREALTIME`.

### 4. MCP Server Contract & Client Manifests
`cvc mcp` exposes **5 tools** over stdio JSON-RPC (`stdout` strictly JSON-RPC, logs on `stderr`), enforcing `MAX_SUMMARY_PAYLOAD_BYTES = 5800` via `enforce_dossier_budget` and `enforce_macro_budget`:
* **Offline read tools** (`read_only_hint = true`, `idempotent_hint = true`, `open_world_hint = false`): `scan`, `get_dossier`, `get_filings`, `get_macro` (pass `allow_stale = true` to bypass cache age gates offline).
* **Network write tool:** `sync_ticker` (sole egress tool; macro state tracked under sentinel symbol `__MACRO__`).

**Repository client manifests** (all invoke `cvc mcp`):
* `.mcp.json` (Claude Code auto-discovery) · `mcp.json` (Antigravity / Cursor) · `plugin.json` (Antigravity metadata) · `.claude-plugin/plugin.json` (Claude Code plugin registry) · `gemini-extension.json` (Gemini CLI).

### 5. Environment Variables, Scripting & Exit Codes
**Scripting behavior:** `link`, `add`/`watch add`, and `remove`/`watch remove` automatically emit JSON when `stdout` is piped/redirected and human text in an interactive TTY (unless `--json` is passed). Headlines follow `[H01] YYYY-MM-DD [Publisher] <Clean Headline>`.

**Exit codes:** `0` success (including graceful fallback to cached rows when non-core crowd sources trip the circuit breaker) · `1` validation, symbol lookup, or cache-staleness error · `2` CLI usage error or local SQLite write failure on `sync` · `3` total upstream failure with no usable cached baseline.

| Variable | Default | Purpose |
|---|---|---|
| `SEC_USER_AGENT` | Built-in fallback | Required by SEC EDGAR (`Name/Ver (you@domain)`) |
| `WIKI_USER_AGENT` | Built-in fallback | Required by Wikimedia API |
| `FINNHUB_API_KEY` | Unset | Optional Finnhub key (quotes, multiples, analyst ratings, earnings) |
| `FRED_API_KEY` | Unset | Optional FRED key (28 macro & net-liquidity series) |
| `CVC_DATA_DIR` | `~/.crowd-vs-cash` | Directory containing `.env` and default `data.db` |
| `CVC_DB_PATH` | `$CVC_DATA_DIR/data.db` | Override SQLite database path |
| `CVC_MAX_CACHE_AGE_HOURS` | `24` | Market/macro freshness gate in hours (`0` forces stale) |
| `CVC_MAX_SEC_CACHE_AGE_HOURS` | `168` | SEC EDGAR freshness gate in hours (`0` forces stale) |
| `CVC_LOG` | `warn` | `tracing` stderr filter (`error`, `warn`, `info`, `debug`) |
| `CVC_NO_BANNER` | Unset | `1` suppresses interactive startup banner |
| `NO_COLOR` | Unset | `1` (or non-empty) disables ANSI colors (overrides `CLICOLOR*`) |
| `CLICOLOR` / `CLICOLOR_FORCE` | Unset | Standard terminal color toggles |
| `COLUMNS` | `116` | Terminal table width override (clamped to `40..=116`) |

</details>