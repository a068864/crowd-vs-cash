# Expectations Audit — Rust Payload Field Guide & Source Fallbacks

Load this reference when `data_completeness.confidence_cap != "high"`, `degraded_dimensions`/`ok_with_caveats`/`optional_enhancers_inactive`/`source_errors` is non-empty, or when verifying exact JSON keys and empirical flag triggers.

---

## 1. Per-Source Degradation & Fallback Matrix

| Source & JSON Path | Common Degraded / Unconfigured State | Handling & Confidence Rule |
| :--- | :--- | :--- |
| **Completeness & Gate Summary** (`data_completeness`, `divergence_context`, `fundamental_context.forensic_summary`) | `confidence_cap` is `"low"` (missing/suspect `valuation`, missing `sec_fundamentals`, both positioning feeds missing, or `>=3` errors) or `"moderate"` (any secondary feed non-`ok`, any `source_errors`, or Finnhub inactive). `forensic_summary.value_trap_gate_active == true` fires on hard accounting/dilution/SBC-negative-FCF/refinancing/filing-keyword traps. | Never exceed `data_completeness.confidence_cap`. Surface `cap_reasons` and `ok_with_caveats` in Caveats. Treat `value_trap_gate_active == true` as a hard block against bullish contrarian verdicts. Honor `archetype_tags` (`bank_or_insurer`, `reit`, `retailer_leases`, `saas_high_sbc`) and `suppressed_metrics`. |
| **Finnhub** (`market_context.{quote, valuation, analyst_ratings, eps_revisions, earnings}`, `attention.news_velocity`) | **No `FINNHUB_API_KEY`:** listed in `data_completeness.optional_enhancers_inactive`; Finnhub returns empty silently (`source_errors: []`); `valuation` falls back to XBRL-only (`thin`), `news_velocity` uses `rss_local` (`thin` until 30d). **Valuation flags:** `share_class_or_adr_mismatch`, `currency_mismatch`, `xbrl_implied_mcap_fallback`, `negative_book_equity`. **Basis:** `earnings` is **non-GAAP** (`bmo`/`amc`/`dmh`) vs. SEC XBRL GAAP diluted EPS; `valuation.fcf_yield_basis` distinguishes `sec_xbrl` vs. `finnhub_equity_p_fcf` (`100 / equity_p_fcf_ttm`). **News cap:** 250-article/15d cap on mega-caps triggers `truncated_baseline` (`status: "thin"`). | Never call unconfigured Finnhub an outage—cite `optional_enhancers_inactive`. On `share_class_or_adr_mismatch`, anchor on XBRL entity multiples (`pb`, `fcf_yield_pct`, `ev_ebitda`, `ev_components`) and Finnhub `pe_ttm`. Never conflate GAAP and non-GAAP EPS. |
| **SEC EDGAR** (`insiders`, `market_context.{sec_fundamentals, recent_filings}`, `fundamental_context`) | **HTTP 403:** placeholder `SEC_USER_AGENT`. **Fetch cap:** `truncated_by_fetch_cap: true` (`thin`). **Non-USD filer:** `valuation.confidence_flag: "currency_mismatch"`. **Zero Form 4 trades:** `status: "ok"` with `reason`. **Expectations scale:** `expectations.base_implied_fcf_cagr_pct`, `historical_fcf_cagr_5y_pct`, and `expectations_gap_pp` are `0..100`; raw `cells[*].implied_fcf_cagr` and `expectations_gap` are fractions (`0.12` = 12%). | On 403, run `sync_and_status(dry_run=true)` (`has_custom_sec_user_agent`). Separate `discretionary_buys`/`other_sells` from `plan_10b5_1_sells`, `exercise_financed_sells_90d_usd`, and `ten_pct_owner_summary`. Always inspect `ev_components` (debt, cash, preferred, minority interest, ASC 842 `operating_lease_liability_usd`). |
| **FINRA Reg SHO** (`short_volume`) | **Missing (`0` rows):** OTC/ADR or CDN failure. **`thin` (`<20` trading days):** `percentile_90d` omitted. **Side effect:** `1..19` FINRA days + non-10b5-1 sales triggers `insiders.confidence_flag: "post_ipo_window"` (`suspect`), which can also fire on a partial FINRA fetch for a mature stock. | Treat FINRA as relative off-exchange daily flow (~40–60% normal), not net short interest. On mature issuers with multi-year XBRL history, note that `post_ipo_window` likely reflects a thin FINRA fetch window. |
| **Polymarket & Kalshi** (`prediction_markets`, `search_prediction_markets`, `macro_regime`) | **Unlinked:** `status: "missing"`, `linked_count: 0`. **Illiquid:** `<$10k` volume or `>10pp` spread → `thin`. **Scales:** linked `prediction_markets`, `implied_fed_path`, `cross_venue_markets` use `0..100`; raw `search_prediction_markets` / `polymarket_macro` / `kalshi_macro` `yes_prob` uses `0.0..=1.0`. **Volume basis:** Polymarket = USD traded; Kalshi = payout notional (`$1`/contract). | Enforce the 1-query discovery cap. Check `relation` (`bullish`/`bearish`/`macro`) before interpreting `yes_prob_pct`. Keep Polymarket USD volume and Kalshi payout notional distinct. |
| **Wikipedia** (`attention.wikipedia`) | **`suspect` (`slug_verified: false`):** redirect/generic/non-company page; `percentile_90d` omitted. **Suppressed spike (`status: "ok"`):** `spike_context` is `obituary_or_biography` or `unconfirmed_cultural_or_brand` with `reason`. | If `slug_verified == false`, cite `reason` and suggest `manage_watchlist(action="update", symbol=..., wiki_slug=...)`. Cross-check spikes against `untrusted_text` `H#` headlines. |
| **News Velocity & Headlines** (`attention.news_velocity`, `narrative`, `untrusted_text`) | **`thin_baseline` (`<30d`):** velocity stats omitted. **`truncated_baseline`:** Finnhub 250/15d cap nulls ratios/percentiles (`status: "thin"`). **`low_volume_floor` (`status: "ok"`):** `<4` clusters or `<2` publishers. | Never interpret nulled percentiles/ratios as spikes. On `thin` velocity, use `unique_clusters_3d`, `distinct_publishers_3d`, `catalyst_share_pct`, and `untrusted_text` `H#` qualitatively. |
| **ApeWisdom** (`attention.retail_chatter`) | **Absent from top-200:** `status: "ok"`, `mentions_24h: 0`, `sample_days: 0` with `reason`. **Accumulating `<30d`:** live `rank`/`mentions_24h`, `percentile_90d` omitted. **API failure:** `status: "missing"`. | Distinguish meaningful quietness (`status: "ok"`, `mentions_24h: 0` → no meme crowding) from outage (`missing`). `rank` is inverted (`1` = hottest). |

---

## 2. Sample-Depth & JSON Key Map (Exact Rust Keys)

* **Completeness & Gates:** `data_completeness.{confidence_cap, cap_reasons, ok_dimensions, degraded_dimensions, ok_with_caveats, optional_enhancers_inactive, source_error_count}`, `divergence_context.{crowd_attention_flags, positioning_flags, valuation_consensus_flags, forensic_trap_flags, quality_moat_flags}`, `fundamental_context.forensic_summary.{archetype_tags, suppressed_metrics, value_trap_signals, value_trap_gate_active, filing_diff_risk_keywords, max_filing_jaccard_churn, operating_lease_pct_debt}`.
* **Valuation & Expectations:** `market_context.valuation.{ev_components, fcf_yield_basis, suppressed_multiples}`, `fundamental_context.expectations.computed.value.{base_implied_fcf_cagr_pct, historical_fcf_cagr_5y_pct, expectations_gap_pp}`.
* **Sample-depth keys by section:**
  * `sample_days`: `wikipedia` (`>=30`), `news_velocity` (`>=30` + truncation guard), `retail_chatter` (`>=30`), `short_volume` (`>=20` trading days), `macro_news_velocity` (`>=7` & `>=4d` baseline).
  * `sample_weeks`: `cftc_macro_cot` (`>=26`).
  * `window_days`: `insiders` (`90`).
  * `snapshot_days`: `eps_revisions` (`>=23d` span).
  * `history_months`: `analyst_ratings` (min `5` analysts).
  * No depth field (`—`): `quote`, `valuation` (`>=4` 5y pts), `earnings`, `sec_fundamentals`, `recent_filings`, `prediction_markets`, `fred_macro`/`treasury_daily` (`>=26` pts & `>=175` days for `percentile_52w`).

---

## 3. Deterministic `empirical_flags` Reference (39 Factual Flags)

All flags are sample-guarded per-source factual triggers (never weighted scores). Thresholds match the literal constants in `src/stats/flags.rs` (enforced by parity test).

Attention (4):
* `wiki_attention_spike` — >=90th percentile or >=1.75x median 7d/90d views, corroborated by financial co-movement or financial article edits.
* `news_volume_spike` — >=4 unique clusters, >=2 publishers, >=95th percentile, and `log_mad_z` >=2.5 or `poisson_tail_p` <=0.005.
* `news_narrative_spike_no_catalyst` — volume spike with `catalyst_share_pct` <40%.
* `retail_chatter_spike` — >=90th percentile with `mentions_24h` >=5, or rank <=25 with a >=2x 24h mention surge over max(prev, 10).

Positioning (7):
* `finra_short_top_decile` — FINRA short-volume 90d percentile >=90.
* `finra_short_bottom_decile` — FINRA short-volume 90d percentile <=10.
* `insider_cluster_buying` — >=2 distinct discretionary buyers in the 90d window.
* `insider_heavy_selling` — >=3 non-plan sell transactions and 0 discretionary buys; suppressed when the 30d trade window closed >14 days before the reference date or when sales are majority exercise-financed.
* `insider_exercise_financed_selling` — exercise-financed sells are >=50% of discretionary sell dollars across >=2 transactions.
* `form_144_supply_cluster` — >=2 Form 144 planned insider sale notices filed within the trailing 90 days.
* `odds_sharp_move` — absolute 7d probability delta >=10pp on a linked prediction market.

Forensic fundamentals (17):
* `sloan_accruals_high` — Sloan accrual ratio >=0.10.
* `sloan_accruals_elevated` — Sloan accrual ratio >=0.05 and <0.10.
* `beneish_m_manipulation_window` — Beneish M-Score > -1.49.
* `beneish_m_grey_zone` — Beneish M-Score > -1.78 and <= -1.49.
* `piotroski_weak` — F-Score <=3 on a complete 9-of-9 profile, or an incomplete profile whose best case stays <=3.
* `high_sbc_burn` — SBC >=50% of OCF, or >=15% of revenue, or (cash-burning) SBC >=50% of burn magnitude.
* `shrine_dilution` — 5y diluted-share CAGR >=5%.
* `ar_outpacing_revenue` — receivables growth minus revenue growth >=10pp.
* `inventory_outpacing_revenue` — inventory growth minus revenue growth >=10pp.
* `compounding_moat` — ROIC 5y median >=15%.
* `buyback_mirage` — gross TTM share repurchases >0 while diluted share count failed to shrink YoY (or SBC >=75% of gross buybacks).
* `uncovered_payout` — common dividends paid exceed SBC-adjusted FCF (or FFO proxy for REITs; inapplicable to banks).
* `refinancing_cliff` — trailing interest coverage >=2.5x drops below 1.75x (or incremental interest >25% of FCF) when repricing near-term debt to benchmark Treasury + OAS; inapplicable to banks.
* `sec_acute_distress_shock` — trailing 90-day SEC submissions contain 8-K Item 4.01 (auditor change), 4.02 (non-reliance/restatement), 2.04 (debt acceleration), or late-filing NT 10-K/10-Q.
* `sec_debt_obligation_event` — trailing 90-day SEC submissions contain 8-K Item 2.03 (new direct financial obligation or off-balance-sheet commitment).
* `contrarian_neglect` — compressed valuation or depressed consensus with intact cash-conversion/accrual forensics, zero 90-day acute SEC distress shocks, and muted retail chatter (mutually exclusive with `crowded_value_trap`).
* `crowded_value_trap` — compressed valuation or >=20% drawdown with elevated retail attention and >=1 fundamental disconfirmation leg (deteriorating forensics, negative EPS revisions, discretionary insider selling / Form 144 cluster, or acute SEC debt/accounting shock; mutually exclusive with `contrarian_neglect`).

Consensus & Valuation (11):
* `analyst_crowded_buy` — buy_pct >=85% (>=5 analysts).
* `analyst_crowded_sell_or_hold` — buy_pct <=25% (>=5 analysts).
* `valuation_pe_bottom_quintile_5y` — P/E <=20th 5y percentile.
* `valuation_pe_top_quintile_5y` — P/E >=80th 5y percentile.
* `valuation_pb_bottom_quintile_5y` — P/B <=20th 5y percentile.
* `valuation_pb_top_quintile_5y` — P/B >=80th 5y percentile.
* `valuation_ev_ebitda_bottom_quintile_5y` — EV/EBITDA <=20th 5y percentile.
* `valuation_ev_ebitda_top_quintile_5y` — EV/EBITDA >=80th 5y percentile.
* `valuation_dislocation_positive_revisions` — any bottom quintile and `rev_30d` >= +2%.
* `valuation_cheap_falling_estimates` — any bottom quintile and `rev_30d` <= -3% or `rev_90d` <= -5%, suppressed if `rev_30d` >= +2%.
* `valuation_rich_falling_estimates` — any top quintile and falling revisions, suppressed if `rev_30d` >= +2%.
