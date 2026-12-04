# Crowd vs. Cash (`cvc`)

**Compare market hype against real-money positioning — right inside your AI assistant.**

When everyone is excited (or terrified) about a stock, it is hard to tell whether the story is already priced in or whether insiders and traders are quietly doing the opposite. **Crowd vs. Cash** pulls free, public data from official filings, market venues, and news feeds into one clean report so your AI assistant (Antigravity, Claude Code, Gemini CLI, Codex, or Cursor) can give you a grounded, hype-vs.-reality check.

* **No paid subscriptions required:** Core data sources are 100% free and need no API keys.
* **No black-box "buy/sell" scores:** You get real numbers, plain-English data-quality warnings, and zero made-up ratings.
* **Private & local:** Everything is stored in a single database file on your own computer.

> **Note:** Crowd vs. Cash is a research tool, not financial advice.

---

## What Can You Ask Your AI Assistant?

Once installed, just ask in plain English:

* *"Run a contrarian scan on **NVDA** — are insiders buying or selling while it's in the news?"*
* *"Check **SPY** and tell me what real-money prediction markets and futures traders are pricing in."*
* *"Scan my watchlist and show me which stocks have unusual attention or insider buying."*
* *"What is the current US macro mood on the Fed, inflation, and recession?"*

---

## What It Checks (in Plain English)

For any US stock or major ETF, `cvc` organizes the facts into five simple buckets:

1. **Public Attention:** How many people are looking up the company on Wikipedia and how much global news coverage it is getting compared to the past 90 days.
2. **News, Velocity & Online Chatter:** Recent headlines (Yahoo Finance, Google News, Finnhub) plus deduplicated 90-day news velocity (`log-MAD z`, Poisson tail, catalyst classification), Reddit/4chan mention rank (ApeWisdom), and Hacker News / Bluesky snippets, cleaned up so your AI can spot hype, panic, or sarcasm.
3. **Company Insiders (SEC Form 4):** What executives and board members are doing with their own money — automatically separated into **discretionary open-market buys**, **routine pre-scheduled (`10b5-1`) sales**, and **other sales**, plus whether multiple insiders acted together in clusters.
4. **Short-Selling Activity (FINRA):** Daily off-exchange short-sale volume compared to the stock's own 90-day history.
5. **Real-Money Prediction Markets:** Live odds and weekly shifts from **Polymarket** and **Kalshi** on events you choose to link to a stock or macro theme.

It also pulls **company revenue & EPS** straight from official SEC filings, recent **material SEC announcements** (`8-K`, activist `13D`), and **futures positioning** (CFTC COT) for major macro ETFs like `SPY`, `QQQ`, `TLT`, `GLD`, and `USO`.

### Built-In Data Safety Checks

You don't have to guess whether a number is trustworthy. Every section carries a simple status badge:

* **`ok`** — Enough history and clean data to interpret.
* **`thin`** — Too little history (for example, a brand-new IPO); percentiles are hidden so you aren't misled.
* **`suspect`** — Something looks off (for example, a broken Wikipedia link or IPO-day insider sales); the reason tells you why.
* **`missing`** — Not available or not applicable (for example, ETFs don't have corporate Form 4 insider filings).

When you check the same stock again later, `cvc` automatically highlights **what changed since your last scan**.

---

## Quick Setup (3 Steps)

### Step 1: Install `cvc`

You need [Rust (`cargo`)](https://rustup.rs/) installed once on your computer. Then run the installer script:

**Windows (PowerShell):**
```powershell
.\scripts\install.ps1
```

**macOS / Linux:**
```bash
./scripts/install.sh
```

> **Windows tip:** If the installer asks for a C compiler, install either [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) or MinGW + `rustup toolchain install stable-x86_64-pc-windows-gnu` and run `cargo +stable-x86_64-pc-windows-gnu install --path .`.

### Step 2: Add Your Contact Email (Free & Required by SEC / Wikipedia)

The installer creates a config file at `~/.crowd-vs-cash/.env`. Open it in any text editor and replace the example email with your own (the SEC and Wikipedia require an email in the app name for free public access):

```env
SEC_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"
WIKI_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"

# Optional (free tier at https://finnhub.io/register):
# Adds live stock quotes, Wall Street analyst ratings, and earnings dates/surprises.
# FINNHUB_API_KEY=""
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

## Everyday CLI Cheat Sheet

```powershell
cvc analyze NVDA                  # Readable summary for a stock or ETF
cvc analyze NVDA --json           # Full structured JSON report (schema cvc.ticker_dossier.v3)
cvc analyze NVDA --refresh        # Force fresh download instead of using local cache
cvc watch add ANT --wiki-slug Anthropic   # Override a stock's Wikipedia page if auto-match is off
cvc watch list                    # See all tracked tickers
cvc watch remove ANT              # Remove a ticker
cvc scan --sort-by flag_count     # Triage watchlist (also: wiki_pct_desc, news_vel_desc, short_pct_desc, insider_buys_desc, odds_move_desc, analyst_buy_desc, pe_asc, fcf_yield_desc)
cvc search-markets "Fed"          # Find live Polymarket & Kalshi contracts
cvc link SPY kalshi <ID> "<Title>" --relation macro   # Attach a prediction market to a ticker
cvc sync                          # Refresh cached data for your whole watchlist
```

---

<details>
<summary><strong>For Developers: Architecture &amp; Schema Overview</strong></summary>

* **Single deterministic Rust binary (`cvc`)** acting as both a CLI (`clap`) and a stdio MCP server (`rmcp`, 7 tools, logs on `stderr`).
* **Local SQLite WAL database** (`~/.crowd-vs-cash/data.db`) with `STRICT` tables, TTL HTTP cache (including FINRA holiday negative caching), API quota ledger, and `dossier_snapshots` for longitudinal diffs (`changes_since_last_scan`).
* **Versioned LLM-friendly schema (`cvc.ticker_dossier.v3`)** with `#[schemars(description = ...)]` on every field, sample-guarded nullable percentiles on a unified `0..100` scale, valuation multiples & 5y percentiles, 90-day deduplicated news velocity, ApeWisdom retail chatter, issuer-verified Form 4 buckets (`10%-owner` & `10b5-1` separated), columnar `CompactTable` arrays (`columns` + `rows`), and a final `untrusted_text` block with `H#`/`S#` IDs stripped of HTML and URLs.
* **Agent guidance files:** `skills/contrarian-scan/SKILL.md` (analytical workflow) and `rules/AGENTS.md` (data-integrity guardrails).

</details>
