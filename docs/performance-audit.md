# `cvc sync` performance and reliability audit

## Scope and method

Audit of normal `cvc sync` for 100–500+ watchlist tickers, covering source orchestration, HTTP caching and limiting, EDGAR and Finnhub request counts, SQLite persistence and query plans, parsing/statistics, and failure isolation. Macro-only FRED, Treasury, CFTC, Kalshi, and Polymarket work is outside this hot path.

No timed network sync was run. Wall-clock figures are analytical estimates from request counts and configured provider limits, not measurements. SQLite query plans were checked with `EXPLAIN QUERY PLAN` against an in-memory database built from all migrations.

## Pre-remediation estimated 100-ticker wall clock

| Scenario | Estimate | Basis |
|---|---:|---|
| Cold, no Finnhub, light Form 4 activity | Approximately 1–5 minutes | Roughly one-minute social-provider rate floor plus sequential latency and persistence |
| Cold, Finnhub enabled | At least 48–64 minutes; plan for approximately 1–1.5 hours | 1,200–1,600 per-ticker Finnhub calls plus nine market-calendar calls at 25 requests/minute |
| Cold, maximal Form 4 backfill | Up to approximately 25 additional minutes without Finnhub | 12,000 XML requests at eight SEC requests/second |
| Warm, fresh TTL caches | Approximately 10–60 seconds | Network mostly avoided; parsing, statistics, and database writes remain |

At 500 tickers, the original Finnhub-only cold floor is approximately 4–5.3 hours. Maximal Form 4 XML backfill alone has a floor of approximately 125 minutes. These are original-code baselines, not estimates of the remediated pipeline. Warm throughput and provider latency distributions remain unmeasured.

## Original findings

Line references in this section identify the audited implementation. The remediation log below records subsequent changes.

### 1. High: Finnhub request amplification dominates cold sync

**Code:** `src/sources/finnhub/mod.rs:40-60`, `src/sources/finnhub/news.rs:13-18,49-109`, `src/service/sync.rs:571-581`, `src/config.rs:28-29`.

Each cold ticker performs six fixed calls plus approximately six baseline half-month news windows, or up to ten news calls after recent-window bisection: 12–16 requests per ticker plus nine market-calendar calls per run. Concurrent endpoint groups do not remove the process-wide 25-requests/minute floor.

**Scaling:** `(ticker_count × 12–16 + 9) / 25` minutes, before retries.

**Fix direction:** Try one 90-day news request first and fall back to bounded half-month windows only when truncated. Preserve 90-day coverage and the ten-call cap.

### 2. High: Sequential ticker processing prevents latency hiding

**Code:** `src/service/sync.rs:589-619`, `src/service/sync.rs:695-899`.

Sources within one ticker run concurrently, but each ticker is awaited before the next begins. Total latency accumulates each ticker's slowest source and persistence latency.

**Fix direction:** Use a small bounded ticker pipeline while retaining shared provider limiters, ordered output, and per-ticker error collection. Concurrency hides latency but cannot remove provider rate floors.

### 3. High: Cold EDGAR Form 4 backfill fetches XML serially

**Code:** `src/sources/edgar/client.rs:200-217`, `src/sources/edgar/mod.rs:29-31`, `src/config.rs:19-20`.

Up to 120 XML documents are fetched sequentially per ticker. At eight SEC requests/second this has a 15-second per-ticker admission floor before latency, retries, submissions, XBRL, and 8-K documents: up to approximately 25 minutes for 100 tickers and 125 minutes for 500.

**Fix direction:** Fetch independent XML documents with small bounded concurrency under the existing SEC limiter. The submissions response is already reused for material filings; there is no duplicate submissions fetch to remove.

### 4. Medium: Warm syncs repeat SQLite writes through one connection

**Code:** `src/db/mod.rs:19-22`, `src/db/repo/insiders.rs:27-55`, `src/service/sync.rs:868-899`.

Repository operations use `spawn_blocking` and multi-row writes generally use transactions. However, cached source results are persisted again, insider replacement deletes/reinserts its applicable record set, and separate per-ticker repository calls serialize on one `Arc<Mutex<Connection>>`.

**Fix direction:** Skip unchanged replacement work where it can be proven from existing data, and add only query-plan-backed indexes. Keep the single-writer design; a connection pool is not warranted.

### 5. Medium: No per-ticker deadline bounds failure latency

**Code:** `src/service/sync.rs:589-619`, `src/sources/mod.rs:230-319`, `src/config.rs:14-17`.

Individual requests have timeouts and bounded retries, but multi-request source operations and the complete ticker have no overall deadline. Error propagation is isolated; error latency is not.

**Fix direction:** Put a deadline around source fetching, record a timeout, and continue with later tickers. Do not interrupt SQLite transactions midway.

### 6. Medium-low: Large response parsing runs in async tasks

**Code:** `src/sources/edgar/client.rs:200-217`, `src/sources/edgar/mod.rs:20`, `src/sources/mod.rs:44,276-312`.

JSON, XBRL, Form 4 XML, RSS/XML, and text cleanup run synchronously in async tasks. Responses are capped at 50 MiB, but a large payload can occupy a runtime worker. No accumulation of every ticker's raw payloads was found.

**Fix direction:** Offload the large EDGAR document parsers with `spawn_blocking`; leave small parsing in place.

### 7. Low: SQLite query-plan gaps

**Code:** `src/db/repo/fundamentals.rs:289-306`, `src/db/repo/insiders.rs:27-55,85-102`, `migrations/0003_performance_indexes.sql:1-10`.

`prune_old_eps_snapshots` scans the full table because `captured_date` has no suitable leading index. The 95-day insider read uses a temporary B-tree for `usd_value` ordering. Insider replacement's `filing_date` predicate is residual after symbol lookup.

**Fix direction:** Add `captured_date` and covering insider-read indexes. Add a filing-date index only if profiling later justifies another write-path index.

### 8. Low: Long runs lack ticker-level progress reporting

**Code:** `src/service/sync.rs:589-643`.

The final report is emitted only after the complete loop. ApeWisdom errors are already passed through `persist_apewisdom`; they are not silently discarded.

**Fix direction:** Emit structured ticker progress through existing tracing without changing the CLI result schema.

## Existing safeguards to preserve

- HTTP clients and process-wide provider limiters are constructed once and shared.
- Provider timeouts, bounded retries, and 50 MiB response caps are present.
- ApeWisdom and Finnhub's market earnings calendar are hoisted outside the ticker loop.
- FINRA is fetched once per watchlist, with four-way date concurrency and per-day failure isolation.
- SQLite WAL, a five-second busy timeout, `spawn_blocking`, and explicit multi-row transactions are present.
- Fresh cache entries avoid network calls; expired-cache pruning and hot cache/evidence reads are indexed.
- Source and per-ticker persistence errors generally do not abort later tickers.

## Prioritized fixes

1. Reduce Finnhub news requests while preserving coverage.
2. Add bounded cross-ticker concurrency.
3. Make Form 4 XML retrieval bounded-concurrent.
4. Avoid proven unchanged database rewrites and add the two useful indexes.
5. Add per-ticker source deadlines and structured progress; offload large EDGAR parsing.

## Remediation log

### Implemented

- **Finnhub news:** `src/sources/finnhub/news.rs` tries one trailing-90-day request on cold/uncached tickers and falls back to bounded half-month/recent-window windows only when truncated at 200 items (discarding the truncated full response). Warm syncs skip the 90-day probe when closed historical half-month buckets are already cached, and recent-window bisection counts remaining queued baseline windows so total calls stay within the ten-call budget.
- **Ticker pipeline:** `src/service/sync.rs` deduplicates explicit symbols and uses `buffer_unordered(4)` across tickers while retaining shared provider clients and limiters. Finnhub per-ticker fetches serialize through a single-permit semaphore so four concurrent tickers do not interleave on the 25 req/min limiter; each task owns its error list and outcomes are sorted by watchlist index before building the report. Structured tracing emits completion order with `completed`, `total`, and `symbol`, without changing CLI or MCP result schemas.
- **Failure deadline:** Each source fetch has an isolated 90-second deadline (Finnhub starts its deadline after acquiring its concurrency permit) so a slow or rate-limited source records a symbol-scoped timeout error without discarding completed results from the other sources.
- **EDGAR Form 4:** Independent XML requests use ordered `buffered(4)` retrieval under the existing SEC limiter. Strict issuer matching, original response-processing order, the 120-document request cap, and the 80 matched-issuer-filing circuit breaker remain. No unsupported accession-checkpoint schema was added.
- **Warm insider writes:** `replace_insider_transactions_for_symbol` skips opening a write transaction when `txs` is empty and SQLite confirms the filing window is already empty in the same lock acquisition. Nonempty results or stale rows still run the replacement transaction; sync metadata is still upserted.
- **SQLite:** Migration `0007_sync_indexes.sql` adds `eps_estimate_snapshots(captured_date)` and `insider_transactions(symbol, trade_date DESC, usd_value DESC)`, and drops the superseded `idx_insider_symbol_date` prefix index. The upgrade test confirms both query plans, removal of the temporary B-tree, and removal of the redundant index. The single SQLite writer and existing transaction design remain unchanged.
- **Not changed:** ApeWisdom failures already propagated through persistence and required no fix. No Form-4-only `spawn_blocking` wrapper, database pool, background-job system, configuration framework, new provider dependency, or broad warm-write abstraction was added.

### Verification

- Focused Finnhub truncation/call-cap/warm-cache, source-deadline, symbol-dedup, Form 4 candidate, insider persistence, and migration/query-plan tests passed.
- `cargo test --locked`: **217 passed, 0 failed**.
- `cargo fmt --all -- --check`: passed.
- Clippy: passed with **0 warnings** after fixing the two warnings introduced during remediation.
- Locked development library build: passed.

### Remaining validation limits

No timed `cvc sync`, live-provider concurrency test, or normal per-ticker latency distribution was collected. Four-way ticker concurrency and the 90-second source-fetch deadline are bounded implementation choices, not benchmark-tuned values. The analytical pre-remediation estimates above must not be presented as measurements or as post-remediation timings.
