# Crowd vs. Cash (`cvc`)

A solo-buildable, zero-API-key **contrarian investing plugin for agentic harnesses** (Antigravity, Claude Code, Gemini CLI, OpenAI Codex, Cursor, and any MCP client).

Instead of maintaining a web frontend, a standalone LLM pipeline, or uncalibrated composite scores, `cvc` is a single deterministic Rust binary (`cvc mcp` stdio server + `cvc` CLI) backed by local SQLite WAL (`~/.crowd-vs-cash/data.db`). It fetches orthogonal crowd-attention and skin-in-the-game datasets, computes strictly descriptive 90-day empirical statistics and objective flags, and lets your host AI harness perform sarcasm-aware contrarian synthesis using the bundled [`skills/contrarian-scan/SKILL.md`](./skills/contrarian-scan/SKILL.md).

## Zero-Key Core Data Sources (2026 Verified)
* **Prediction Markets:** Polymarket (Gamma + CLOB) and Kalshi Trade API v2 (public GETs)
* **Insider Positioning:** SEC EDGAR (`company_tickers.json`, `submissions`, raw Form 4 XML open-market `P`/`S` rows with `10b5-1` detection)
* **Short-Sale Pressure:** FINRA Reg SHO daily consolidated NMS files (`CNMSshvolYYYYMMDD.txt`, supporting post-Feb 23, 2026 fractional share decimals)
* **Retail & Media Attention:** Wikimedia REST v1 90-day daily Pageviews + GDELT 2.0 DOC (`timelinevol`, `timelinetone`, strictly serialized)
* **Headlines & Social Snippets:** Google News RSS + Hacker News Algolia *(Bluesky public `searchPosts` is opt-in via `CVC_ENABLE_BLUESKY=1` due to Bunny CDN `403` blocks on unauthenticated clients)*

## Architecture & Tech Stack

* **Runtime & Dual Interface:** Single Rust 2024 async binary (`cvc`, `tokio`) serving both a stdio JSON-RPC MCP server (`rmcp` + `schemars`, 7 tools, `tracing` logs to `stderr`) and a `clap` CLI (`src/mcp.rs`, `src/cli.rs`).
* **Orchestration & Pure Stats:** `CvcService` (`src/service.rs`) fans out across sources concurrently with `tokio::join!`, isolates partial upstream failures into `source_errors[]`, and computes purely descriptive 90-day medians/percentiles, Form 4 (`P`/`S` + `10b5-1`) rollups, and sample-guarded `empirical_flags` (`src/stats.rs`).
* **HTTP, Rate Limits & Parsing:** `reqwest` (`rustls-tls`) with 3 `User-Agent`-scoped clients (`default`, `sec`, `wiki`), `governor` token-bucket limiters, a Wikimedia `Semaphore(2)`, a serialized 7.5s GDELT `Mutex` gate, and `quick-xml` / `serde_json` / `blake3` parsers (`src/sources/*`).
* **Local Persistence & Caching:** Bundled SQLite 3 (`rusqlite`) in `WAL` mode (`Arc<Mutex<Connection>>` + `spawn_blocking`) at `~/.crowd-vs-cash/data.db` with 8 `STRICT` tables—including a TTL `raw_http_cache` (with FINRA holiday negative caching) and `api_quota_ledger` (`src/db/*`, `migrations/0001_initial.sql`).
* **Agentic Synthesis Layer:** No web UI or in-binary LLM—host harnesses load the bundled manifests, `rules/AGENTS.md`, and `skills/contrarian-scan/SKILL.md` to reason over raw JSON dossiers.

```mermaid
flowchart TD
    subgraph Host["Host AI Harnesses & CLI Users"]
        AI["AI Harnesses (Antigravity, Claude Code, Gemini CLI, Codex, Cursor)"]
        SKILL["Manifests + skills/contrarian-scan/SKILL.md + rules/AGENTS.md"]
        USER["Terminal User"]
        SKILL -.-> AI
    end

    subgraph Binary["cvc (Single Rust 2024 Async Binary)"]
        MCP["MCP Server (src/mcp.rs, rmcp stdio, 7 tools)"]
        CLI["CLI (src/cli.rs, clap)"]
        SVC["CvcService (src/service.rs, tokio::join! fan-out)"]
        STATS["Stats Engine (src/stats.rs, 90d percentiles & flags)"]
        CFG["AppConfig (src/config.rs, dotenvy)"]
        DB[("SQLite WAL (src/db/*, rusqlite bundled, 8 STRICT tables + TTL cache)")]
        SRC["Source Adapters (src/sources/*, reqwest, governor, GDELT Mutex, quick-xml)"]

        MCP --> SVC
        CLI --> SVC
        CFG -.-> SVC
        SVC --> STATS
        SVC <--> DB
        SVC --> SRC
        SRC <--> DB
    end

    subgraph External["Zero-Key Upstream APIs (HTTPS)"]
        SKIN["Skin-in-the-Game: Polymarket, Kalshi v2, SEC EDGAR Form 4, FINRA Reg SHO"]
        ATTN["Attention & Narrative: Wikimedia, GDELT 2.0, Google News RSS, HN, Bluesky"]
    end

    AI -->|"JSON-RPC stdio"| MCP
    USER -->|"CLI commands"| CLI
    SRC --> SKIN
    SRC --> ATTN
```

## Quick Start

```powershell
# Windows (builds `cvc.exe` into %USERPROFILE%\.cargo\bin and links Antigravity plugin)
.\scripts\install.ps1
```

Edit `~/.crowd-vs-cash/.env` with your contact info for `SEC_USER_AGENT` and `WIKI_USER_AGENT` (required by SEC EDGAR and Wikimedia).

### CLI Usage
```powershell
cvc status
cvc watch add NVDA
cvc analyze NVDA
cvc search-markets "Fed"
cvc macro
cvc scan --sort-by flag_count
```

### Cross-Harness Plugin Compatibility
The repository root ships manifests for all major harnesses without duplicating skills or rules:
* **Agent Plugins 1.0:** `plugin.json` + `mcp.json` + `skills/contrarian-scan/SKILL.md`
* **Antigravity:** `plugin.json` + `mcp_config.json` + `rules/AGENTS.md` + `skills/contrarian-scan/SKILL.md`
* **Claude Code:** `.claude-plugin/plugin.json` + `.mcp.json` + `skills/contrarian-scan/SKILL.md`
* **Gemini CLI:** `gemini-extension.json` + `AGENTS.md` + `skills/contrarian-scan/SKILL.md`
* **Codex / Cursor / OpenCode:** `AGENTS.md` + `cvc mcp` stdio server
