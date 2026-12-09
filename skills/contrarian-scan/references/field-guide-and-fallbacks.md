# Contrarian Scan — Field Guide & Source Fallbacks

Load this reference when `source_errors` is non-empty, a dimension is `thin`/`missing`/`suspect`, a `status == "ok"` section carries a `reason` or `confidence_flag`, or when checking exact empirical flag thresholds.

---

## 1. Per-Source Degradation & Fallback Matrix

| Source & Dossier Section | Common Failure / Unconfigured State | How to Handle & Communicate |
| :--- | :--- | :--- |
| **Finnhub** (`quote`, `valuation`, `analyst_ratings`, `eps_revisions`, `earnings`, `news_velocity`) | **No `FINNHUB_API_KEY`:** Finnhub returns empty **silently** (`source_errors: []`); `quote`/`analyst_ratings`/`earnings`/`eps_revisions` become `missing`, `valuation` falls back to XBRL-only (`thin`), and `news_velocity` uses `rss_local` (`thin` until 30d local history). **Rate limit (429):** logged in `source_errors`. **Valuation flags:** `share_class_or_adr_mismatch` (e.g. `BRK-B` 52w/EPS in Class A units), `currency_mismatch`, `xbrl_implied_mcap_fallback`, `negative_book_equity`. **Earnings basis & `hour`:** Finnhub `earnings` uses **non-GAAP** actuals vs. street estimates (unlike SEC XBRL GAAP diluted EPS); `"bmo"` = before market open, `"amc"` = after market close, `"dmh"` = during market hours. **Free-tier news cap:** Finnhub caps company news at 250 articles per 15-day window on mega-caps, causing `news_velocity` `status: "thin"` + `confidence_flag: "truncated_baseline"`. | Do **not** treat silent missing Finnhub sections as an outage—check `sync_and_status(dry_run=true)` (`active_optional_sources`). Anchor on SEC XBRL (`sec_fundamentals`) + RSS headlines, and optionally note that setting a free `FINNHUB_API_KEY` unlocks quotes, 5y valuation percentiles, analyst ratings, and earnings. When `share_class_or_adr_mismatch` appears, rely on entity-level XBRL-first multiples (`pb`, `fcf_yield_pct`, `ev_ebitda`) and Finnhub `pe_ttm` (`peTTM`). Note `fcf_yield_pct` falls back to equity `100 / pfcfShareTTM` when USD XBRL is absent, never `FCF / EV`. Never conflate Finnhub non-GAAP EPS with SEC GAAP diluted EPS. |
| **SEC EDGAR** (`insiders`, `sec_fundamentals`, `recent_filings`) | **HTTP 403:** placeholder `SEC_USER_AGENT` in `~/.crowd-vs-cash/.env`. **Fetch cap:** `truncated_by_fetch_cap: true` (`status: "thin"`). **Unresolved CIK:** `status: "missing"`. **Non-USD filer:** `valuation.confidence_flag: "currency_mismatch"`. **Zero Form 4 trades:** `status: "ok"` with `reason`. | On 403/config issues, run `sync_and_status(dry_run=true)` (`has_custom_sec_user_agent`) and tell the user to set a real contact email in `SEC_USER_AGENT`. Always note `skipped_non_issuer_filings`, `ten_pct_owner_summary`, and `plan_10b5_1_buys` (when present). |
| **FINRA Reg SHO** (`short_volume`) | **Missing (`0` rows):** OTC/ADR not in `CNMSshvol`/`FORFshvol`, brand-new IPO, or CDN 403/404. **`thin` (`<20` trading days):** `percentile_90d` omitted. **Side effect:** `1..19` FINRA days + non-`10b5-1` insider sales triggers `insiders.status: "suspect"` (`post_ipo_window`), which can also fire on a partial FINRA outage for a mature stock. | Explain that short-flow read is unavailable (`missing`/`thin`). If `insiders.confidence_flag == "post_ipo_window"` appears on a mature multi-year company (e.g., multi-year XBRL history), note that a thin FINRA fetch window—not an actual IPO—likely triggered the guard. |
| **Polymarket & Kalshi** (`prediction_markets`, `search_prediction_markets`, `macro_regime`) | **Unlinked:** `status: "missing"`, `linked_count: 0`. **Illiquid:** `<$10k` volume or `>10pp` spread → `status: "thin"`. **Scale difference:** `yes_prob` is `0.0..=1.0` in `search_prediction_markets` and raw `polymarket_macro`/`kalshi_macro` vs. `0..100` in linked `prediction_markets`, `implied_fed_path`, and `cross_venue_markets`. **Volume basis:** Polymarket reports USD traded; Kalshi reports payout notional (`$1`/contract on standard binaries, scaled by `notional_value`), not cash premium traded. | Respect the 1-query discovery cap; Kalshi skews macro (`KXFED`, `KXCPI`) with sparse single-stock coverage. Always check `relation` (`bullish`/`bearish`/`macro`) before interpreting `yes_prob_pct` direction, and keep Polymarket USD volume vs. Kalshi payout-notional volume distinct when comparing liquidity. |
| **Wikipedia** (`attention.wikipedia`) | **403/429:** placeholder `WIKI_USER_AGENT`. **`suspect` (`slug_verified: false`):** redirect, percent-encoded, generic, or non-company page; `percentile_90d` omitted. **Suppressed spike (`status: "ok"`):** `spike_context` is `obituary_or_biography` or `unconfirmed_cultural_or_brand` with explanatory `reason`. | If `slug_verified == false`, cite `reason` and suggest `manage_watchlist(action="update", symbol=..., wiki_slug=...)` (or `cvc watch add <SYM> --wiki-slug <SLUG>`). Always cross-check high Wikipedia spikes against `untrusted_text` headlines for obituary/cultural noise. |
| **News Velocity & Headlines** (`attention.news_velocity`, `narrative`, `untrusted_text`, `macro_news_velocity`) | **`thin_baseline` (`<30d` equity / `<7d` macro):** velocity stats omitted. **`truncated_baseline`:** Finnhub 250-article/15d cap leaves empty 3d windows on mega-caps; `median_90d_3d_clusters`, `ratio_3d_to_90d_median`, `percentile_90d`, `log_mad_z`, and `poisson_tail_p` are nulled (`status: "thin"`). **`low_volume_floor` (`status: "ok"`):** `<4` clusters or `<2` publishers. **Zero 90d median:** `ratio_3d_to_90d_median` is `null` while percentile/z/Poisson remain populated. Seeking Alpha is always-on (share-class symbols resolved to dots; missing feeds negative-cached). | When `news_velocity` is `thin` (including `truncated_baseline`), never treat nulled ratios/percentiles as spikes—use `unique_clusters_3d`, `distinct_publishers_3d`, `catalyst_share_pct`, and `event_breakdown_3d` qualitatively alongside `untrusted_text` `H#` rows. |
| **ApeWisdom** (`attention.retail_chatter`) | **Absent from top-200:** `status: "ok"`, `mentions_24h: 0`, `sample_days: 0` with `reason`. **Accumulating `<30d`:** `status: "ok"`, live `rank`/`mentions_24h` present, `percentile_90d` omitted. **API failure:** `status: "missing"`. | Distinguish **meaningful quietness** (`status: "ok"`, `mentions_24h: 0` → no meme crowding) from **outage** (`status: "missing"`). Remember `rank` is **inverted** (`1` = most discussed), while `changes_since_last_scan.material_metric_moves` tracks `retail_chatter_z_score` (`mentions_log_mad_z`, where positive delta means chatter surged). |
| **CFTC COT** (`macro_regime` → `cftc_macro_cot`, `copper_gold`) | **12 contracts** (9 TFF financial + 3 Disaggregated commodity). **`thin` (`sample_weeks < 26`):** `percentile_52w` and fast/slow percentiles omitted. **Release lag:** Tuesday positions publish Fridays (normal 3–10d lag). **Structural basis trade:** `UST 10Y NOTE` & `UST 2Y NOTE` often show large negative `fast_vs_slow_divergence_pp`. | Note normal weekly publication lag rather than flagging a 5-day-old report as broken. Discount Treasury fast/slow splits as cash-futures basis trades unless corroborated by yield/funding moves. |
| **FRED & Treasury** (`macro_regime` → `fred_macro`, `treasury_daily`, `upcoming_catalysts`) | **No `FRED_API_KEY`:** listed in `optional_enhancers_inactive`; `fred_macro` retains zero-key Cboe `VIXCLS`, `VIX3M`, and `DERIVED_VIX_VIX3M_RATIO` while FRED rates/credit/labor/liquidity series and `yield_curve_states` are absent, and CPI/NFP/PCE dates fall back to `source: "estimated_schedule"`. **Short history:** `percentile_52w` omitted if `<26` pts or `<175` calendar days. | Never treat unconfigured FRED as an outage—use zero-key `treasury_daily`, Cboe `VIXCLS`/`VIX3M`/`DERIVED_VIX_VIX3M_RATIO`, CFTC COT, and prediction markets, and flag any `estimated_schedule` catalyst dates. For deep macro/plumbing audits, use the `macro-explain` skill. |

---

## 2. Sample-Depth Field Map (Exact Rust Keys)

Different sections report sample depth under different field names (use the matching key in your Snapshot Table):
* `sample_days`: `wikipedia` (guard `>=30`), `news_velocity` (`>=30` calendar span, plus truncation check), `retail_chatter` (`>=30`), `short_volume` (`>=20` trading days), `macro_news_velocity` (`>=7` & `>=4d` baseline, in `macro_regime`).
* `sample_weeks`: `cftc_macro_cot` (`>=26`, in `macro_regime`).
* `window_days`: `insiders` (fixed `90`).
* `snapshot_days`: `eps_revisions` (`>=23d` span required for `rev_30d_pct`/`rev_90d_pct`).
* `history_months`: `analyst_ratings` (min `5` analysts required for `status: "ok"`).
* None (`—`): `quote`, `valuation` (5y series requires `>=4` quarterly points, with annual fallback), `earnings`, `sec_fundamentals`, `recent_filings`, `prediction_markets`, `fred_macro`/`treasury_daily` (`percentile_52w` requires `>=26` pts & `>=175` calendar days).

---

## 3. Deterministic `empirical_flags` Reference (31 Factual Flags)

All flags are sample-guarded per-source factual triggers (never weighted scores). Thresholds are the literal constants in `src/stats/flags.rs`; a parity test keeps this list and the code in sync. Each flag starts its own bullet.

Attention (4):
* `wiki_attention_spike` — >=90th percentile or >=1.75x median 7d/90d views, corroborated by financial co-movement or financial article edits.
* `news_volume_spike` — >=4 unique clusters, >=2 publishers, >=95th percentile, and `log_mad_z >=2.5` or `poisson_tail_p <=0.005`.
* `news_narrative_spike_no_catalyst` — volume spike with `catalyst_share_pct <40%`.
* `retail_chatter_spike` — >=90th percentile with `mentions_24h >=5`, or rank <=25 with a >=2x 24h mention surge over max(prev, 10).

Positioning (6):
* `finra_short_top_decile` — FINRA short-volume 90d percentile >=90.
* `finra_short_bottom_decile` — FINRA short-volume 90d percentile <=10.
* `insider_cluster_buying` — >=2 distinct discretionary buyers in the 90d window.
* `insider_heavy_selling` — >=3 non-plan sell transactions and 0 discretionary buys; suppressed when the 30d trade window closed more than 14 days before the reference date or when sales are majority exercise-financed.
* `insider_exercise_financed_selling` — exercise-financed sells are >=50% of discretionary sell dollars across >=2 transactions.
* `odds_sharp_move` — absolute 7d probability delta >=10pp on a linked prediction market.

Forensic fundamentals (10):
* `sloan_accruals_high` — Sloan accrual ratio >=0.10.
* `sloan_accruals_elevated` — Sloan accrual ratio >=0.05 and <0.10.
* `beneish_m_manipulation_window` — Beneish M-Score > -1.49.
* `beneish_m_grey_zone` — Beneish M-Score > -1.78 and <= -1.49.
* `piotroski_weak` — F-Score <=3 on a complete 9-of-9 profile, or an incomplete profile whose even-best case (score plus missing components) stays <=3.
* `high_sbc_burn` — SBC >=50% of OCF, or >=15% of revenue, or (cash-burning) SBC >=50% of the burn magnitude.
* `shrine_dilution` — 5y diluted-share CAGR >=5%.
* `ar_outpacing_revenue` — receivables growth minus revenue growth >=10pp.
* `inventory_outpacing_revenue` — inventory growth minus revenue growth >=10pp.
* `compounding_moat` — ROIC 5y median >=15%.

Consensus & Valuation (11):
* `analyst_crowded_buy` — buy_pct >=85% (>=5 analysts).
* `analyst_crowded_sell_or_hold` — buy_pct <=25% (>=5 analysts).
* `valuation_pe_bottom_quintile_5y` — P/E <=20th 5y percentile.
* `valuation_pe_top_quintile_5y` — P/E >=80th 5y percentile.
* `valuation_pb_bottom_quintile_5y` — P/B <=20th 5y percentile.
* `valuation_pb_top_quintile_5y` — P/B >=80th 5y percentile.
* `valuation_ev_ebitda_bottom_quintile_5y` — EV/EBITDA <=20th 5y percentile.
* `valuation_ev_ebitda_top_quintile_5y` — EV/EBITDA >=80th 5y percentile.
* `valuation_dislocation_positive_revisions` — any bottom quintile and `rev_30d >= +2%`.
* `valuation_cheap_falling_estimates` — any bottom quintile and `rev_30d <= -3%` or `rev_90d <= -5%`, suppressed if `rev_30d >= +2%`.
* `valuation_rich_falling_estimates` — any top quintile and falling revisions, suppressed if `rev_30d >= +2%`.
