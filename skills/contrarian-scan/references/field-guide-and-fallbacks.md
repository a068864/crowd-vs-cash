# Contrarian Scan — Field Guide & Source Fallbacks

Load this reference when `source_errors` is non-empty, a dimension is `thin`/`missing`/`suspect`, a `status == "ok"` section carries a `reason` or `confidence_flag`, or when checking exact empirical flag thresholds.

---

## 1. Per-Source Degradation & Fallback Matrix

| Source & Dossier Section | Common Failure / Unconfigured State | How to Handle & Communicate |
| :--- | :--- | :--- |
| **Finnhub** (`quote`, `valuation`, `analyst_ratings`, `eps_revisions`, `earnings`, `news_velocity`) | **No `FINNHUB_API_KEY`:** Finnhub returns empty **silently** (`source_errors: []`); `quote`/`analyst_ratings`/`earnings`/`eps_revisions` become `missing`, `valuation` falls back to XBRL-only (`thin`), and `news_velocity` uses `rss_local` (`thin` until 30d local history). **Rate limit (429):** logged in `source_errors`. **Multi-class mismatch (`BRK-B`):** Finnhub 52w range or EPS may use Class A units (`confidence_flag: "share_class_or_adr_mismatch"`). **Earnings `hour`:** `"bmo"` = before market open, `"amc"` = after market close, `"dmh"` = during market hours. | Do **not** treat silent missing Finnhub sections as an outage—check `sync_and_status(dry_run=true)` (`active_optional_sources`). Anchor on SEC XBRL (`sec_fundamentals`) + RSS headlines, and optionally note that setting a free `FINNHUB_API_KEY` unlocks quotes, 5y valuation percentiles, analyst ratings, and earnings. When `share_class_or_adr_mismatch` appears, flag that Finnhub per-share numbers use another share class and rely on entity-level XBRL-first multiples (`pb`, `fcf_yield_pct`, `ev_ebitda`) and Finnhub `pe_ttm` (`peTTM`). Note `fcf_yield_pct` falls back to equity `100 / pfcfShareTTM` (P/FCF) when USD XBRL is absent, never `FCF / EV`. |
| **SEC EDGAR** (`insiders`, `sec_fundamentals`, `recent_filings`) | **HTTP 403:** placeholder `SEC_USER_AGENT` in `~/.crowd-vs-cash/.env`. **Fetch cap:** `truncated_by_fetch_cap: true` (`status: "thin"`). **Unresolved CIK:** `status: "missing"`. **Non-USD filer:** `valuation.confidence_flag: "currency_mismatch"`. **Zero Form 4 trades:** `status: "ok"` with `reason`. | On 403/config issues, run `sync_and_status(dry_run=true)` (`has_custom_sec_user_agent`) and tell the user to set a real contact email in `SEC_USER_AGENT`. Always note `skipped_non_issuer_filings`, `ten_pct_owner_summary`, and `plan_10b5_1_buys` (when present). |
| **FINRA Reg SHO** (`short_volume`) | **Missing (`0` rows):** OTC/ADR not in `CNMSshvol`/`FORFshvol`, brand-new IPO, or CDN 403/404. **`thin` (`<20` trading days):** `percentile_90d` omitted. **Side effect:** `1..19` FINRA days + non-`10b5-1` insider sales triggers `insiders.status: "suspect"` (`post_ipo_window`), which can also fire on a partial FINRA outage for a mature stock. | Explain that short-flow read is unavailable (`missing`/`thin`). If `insiders.confidence_flag == "post_ipo_window"` appears on a mature multi-year company (e.g., multi-year XBRL history), note that a thin FINRA fetch window—not an actual IPO—likely triggered the guard. |
| **Polymarket & Kalshi** (`prediction_markets`, `search_prediction_markets`, `macro_regime`) | **Unlinked:** `status: "missing"`, `linked_count: 0`. **Illiquid:** `<$10k` volume or `>10pp` spread → `status: "thin"`. **Scale difference:** `yes_prob` is `0.0..=1.0` in search/macro vs. `yes_prob_pct` `0..100` in linked markets. | Respect the 1-query discovery cap; Kalshi skews macro (`KXFED`, `KXCPI`) with sparse single-stock coverage. Always check `relation` (`bullish`/`bearish`/`macro`) before interpreting `yes_prob_pct` direction. |
| **Wikipedia** (`attention.wikipedia`) | **403/429:** placeholder `WIKI_USER_AGENT`. **`suspect` (`slug_verified: false`):** redirect, percent-encoded, generic, or non-company page; `percentile_90d` omitted. **Suppressed spike (`status: "ok"`):** `spike_context` is `obituary_or_biography` or `unconfirmed_cultural_or_brand` with explanatory `reason`. | If `slug_verified == false`, cite `reason` and suggest `manage_watchlist(action="update", symbol=..., wiki_slug=...)` (or `cvc watch add <SYM> --wiki-slug <SLUG>`). Always cross-check high Wikipedia spikes against `untrusted_text` headlines for obituary/cultural noise. |
| **News Velocity & Headlines** (`attention.news_velocity`, `narrative`, `untrusted_text`) | **`rss_local` baseline `<30d`:** `status: "thin"` (`percentile_90d`, `log_mad_z`, `poisson_tail_p` omitted). **Seeking Alpha off by default.** | When `news_velocity` is `thin`, use `unique_clusters_3d`, `distinct_publishers_3d`, `catalyst_share_pct`, and `event_breakdown_3d` qualitatively alongside `untrusted_text` `H#` rows. |
| **ApeWisdom** (`attention.retail_chatter`) | **Absent from top-200:** `status: "ok"`, `mentions_24h: 0`, `sample_days: 0` with `reason`. **Accumulating `<30d`:** `status: "ok"`, live `rank`/`mentions_24h` present, `percentile_90d` omitted. **API failure:** `status: "missing"`. | Distinguish **meaningful quietness** (`status: "ok"`, `mentions_24h: 0` → no meme crowding) from **outage** (`status: "missing"`). Remember `rank` is **inverted** (`1` = most discussed; negative rank delta in `metric_deltas` means chatter surged). |
| **CFTC COT** (`macro_regime` → `cftc_macro_cot`) | **`thin` (`<26w`):** `percentile_52w` omitted. **Release lag:** Tuesday positions publish Fridays (normal 3–10d lag). | Note normal weekly publication lag rather than flagging a 5-day-old report as broken. |

---

## 2. Sample-Depth Field Map (Exact Rust Keys)

Different sections report sample depth under different field names (use the matching key in your Snapshot Table):
* `sample_days`: `wikipedia` (guard `>=30`), `news_velocity` (`>=30` calendar span), `retail_chatter` (`>=30`), `short_volume` (`>=20` trading days).
* `sample_weeks`: `cftc_macro_cot` (`>=26`, in `macro_regime`).
* `window_days`: `insiders` (fixed `90`).
* `snapshot_days`: `eps_revisions` (`>=23d` span required for `rev_30d_pct`/`rev_90d_pct`).
* `history_months`: `analyst_ratings` (min `5` analysts required for `status: "ok"`).
* None (`—`): `quote`, `valuation` (5y series requires `>=4` quarterly points, with annual fallback), `earnings`, `sec_fundamentals`, `recent_filings`, `prediction_markets`.

---

## 3. Deterministic `empirical_flags` Reference (16 Factual Flags)

All flags are sample-guarded per-source factual triggers (never weighted scores):
* **Attention (4):** `wiki_attention_spike` (`>=90th` pctl or `>=1.75x` med, financial co-movement verified), `news_volume_spike` (`>=4` clusters, `>=2` pubs, `>=95th` pctl, `log_mad_z >=2.5` or `poisson_tail_p <=0.005`), `news_narrative_spike_no_catalyst` (`catalyst_share_pct <40%`), `retail_chatter_spike` (`>=90th` pctl or `rank <=25` with `2x` 24h mention surge).
* **Positioning (5):** `finra_short_top_decile` / `finra_short_bottom_decile`, `insider_cluster_buying` (`>=2` distinct discretionary buyers in 90d), `insider_heavy_selling` (`>=3` non-`10b5-1` sell txs & `0` discretionary buys), `odds_sharp_move` (`|7d delta| >=10pp`).
* **Consensus & Valuation (7):** `analyst_crowded_buy` (`buy_pct >=85%`), `analyst_crowded_sell_or_hold` (`buy_pct <=25%`), `valuation_bottom_quintile_5y` (`<=20th` pctl on P/E, P/B, or EV/EBITDA), `valuation_top_quintile_5y` (`>=80th` pctl), `valuation_dislocation_positive_revisions` (bottom quintile + `rev_30d >= +2%`), `valuation_cheap_falling_estimates` (bottom quintile + `rev_30d <= -3%` or `rev_90d <= -5%`), `valuation_rich_falling_estimates` (top quintile + falling revisions).
