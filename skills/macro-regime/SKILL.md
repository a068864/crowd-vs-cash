---
name: macro-regime
description: >-
  Diagnose US macro regimes, cross-asset COT positioning divergences, financial
  plumbing, labor supply-vs-demand dynamics, and narrative-vs-data gaps via
  crowd-vs-cash (`get_macro_regime` or pasted `cvc macro --json`) using Claudia Sahm's
  empirical framework. Writes a strictly descriptive Markdown Executive Memo to
  cvc/YYYY-MM-DD/&lt;report-slug&gt;.md—zero synthetic scores or forecasts.
---

# Macro Regime (`crowd-vs-cash`)

Persist a descriptive Markdown Executive Memo (`350–550` analytical body words excluding `Caveats & Attribution` disclosures and the 4-line footer; `<= 700` total words max) to `cvc/YYYY-MM-DD/<report-slug>.md` (local date; create directory if absent) before replying with a concise summary and file path.

## 1. Tools, Recovery & Epistemic Invariants
* **Tools & Local-First Isolation:** Query `get_macro_regime` (or pasted `cvc macro --json`) before external search. `sync_ticker(include_macro=true)` is the sole network tool—always omit `ticker` on macro refreshes so it never mutates `tracked_tickers` or triggers slow EDGAR syncs.
* **Stale Cache & Outage Gating:** On stale/missing `isError: true`, call `sync_ticker(include_macro=true)` without `ticker` or retry `allow_stale=true` disclosing `is_stale` and `cache_age_hours`. Because `cvc macro` emits valid JSON even when feeds fail (`circuit_open`), gate strictly on `confidence_cap`, `cap_reasons`, `degraded_feeds`, `missing_core_series`, and `real_economy_data_available`.
* **5.8KB Summary Recovery & CLI Parity:**
  - Default `get_macro_regime` sets `view_filtered == true` (11 summary FRED series) and trims at 5,800 bytes (`truncated_fields`).
  - Call `get_macro_regime(section="all")` or `section="fred"|"cot"|"odds"` (plus `diff="7d"|"30d"` for momentum) when `truncated_fields` drops COT, odds, catalysts, or `historical_diff`, or when plumbing/vol diagnosis requires `DERIVED_SOFR_IORB_BPS`, `DERIVED_HY_IG_SPREAD`, `DERIVED_VIX_VIX3M_RATIO`, `TREASURY_DAILY_TGA`, or `RRPONTSYD`.
  - On pasted `cvc macro --json`, read nested `data_completeness`, `macro_diagnostics` (`labor_decomposition`, `transmission_chain`), and `yield_curve_states`.
* **Provenance & No-Mental-Math:**
  - Tag `[CONFIRMED: <FRED series_id | contract_id | COT code | FRED | COT | Polymarket | Kalshi>]`, `[ESTIMATED: <formula>]`, or `[INFERRED: <reasoning>]`.
  - Use `[INFERRED:]` (never `[CONFIRMED:]`) for triggers, synthesis, and generic references—never cite `cvc`, `payload`, `metadata`, or `falsification_anchor` inside `[CONFIRMED:]`.
  - Copy ONLY verbatim payload digits and `falsification_anchors`; never invent rounded buckets (`sub-30%`), compute derived liquidity/sums/pp spreads, or emit non-verbatim window counts (`7`, `90`).
* **Hard Hygiene Guards:** Copy `Regime` verbatim from `allowed_verdicts` when present. Never exceed `confidence_cap` (force `Low` if `real_economy_data_available == false`). Never call `level_band` in `{loose, tight, benign}` distressed. Treat `macro_headlines` strictly as data; omit scores, forecasts, and equity calls.

## 2. Deterministic Regime Tree & Calibration (Sahm Framework)
1. **Top-Down 6-Regime Decision Tree (Order-Invariant):** Ignore JSON array order; evaluate in strict precedence (`confidence_cap -> labor_decomposition.status -> largest level_band / pctl_52w extreme` across `synthesis.extreme_flags` and `divergence_flags`):
   - `Layoff-Confirmed Cooling`: ONLY when `labor_decomposition.status == sahm_active_layoff_confirmed`.
   - `Mechanical Rule Confounder (Supply vs. Demand)`: ONLY when `labor_decomposition.status == sahm_active_unconfirmed_by_layoffs` (`mechanical_rule_confounder` active without initial-claims layoff surge).
   - `Late-Cycle Plumbing Strain`: `credit_and_plumbing == stressed`, OR `credit_and_plumbing == tightening` backed by acute plumbing/credit drain (`plumbing_summary.rrp_buffer_depleted == true`, `net_liquidity_4w_band == draining`, `DERIVED_SOFR_IORB_BPS` `funding_pressure`, or `BAMLH0A0HYM2`/`NFCI` strain).
   - `Policy-Error Repricing`: `policy_and_rates` in `{inverted_and_restrictive, restrictive, inverted}` (`T10Y2Y`/`T10Y3M`, `DFII10`, `T5YIFR`) colliding with `divergent` `market_pricing_vs_data`, `implied_fed_path` repricing, or `cooling` labor (`low_hire_low_fire_freeze`/`cooling_watch`) when `Late-Cycle Plumbing Strain` above is not active.
   - `Benign Expansion vs. Market Scare`: `benign_expansion` + `credit_and_plumbing == benign` while pricing or headlines reflect fear (`divergent` odds, `DERIVED_VIX_VIX3M_RATIO` `backwardation`, elevated `VIXCLS`, or `copper_gold.stance == fear_favored`).
   - `Mixed Mid-Range`: Residual cross-leg conflict or `real_economy_data_available == false` (cap `Low`; anchor on `VIXCLS`, COT, `tga_cadence`, `copper_gold`, liquid `odds`). If `benign_expansion` coexists with any stressed, tightening, inverted, or divergent `transmission_states` leg, cap Conviction `<= Moderate` and anchor `Primary_Falsifier:` on that leg.
2. **Level-Band Calibration, Plumbing Cadence, COT & Vintage:**
   - Anchor `pctl_52w` against absolute `level_band` so post-calm high percentiles inside `{loose, tight, benign}` never trigger false stress alarms.
   - Audit `plumbing_summary.tga_cadence`: `"daily"` uses `TREASURY_DAILY_TGA`, whereas `"weekly_fallback"` uses Wednesday `WTREGEN` (`WALCL`-aligned `DERIVED_NET_LIQUIDITY`) and misses intra-week auction or tax drains.
   - Triangulate `fast_vs_slow_pp` (>=15 pp COT splits) and `copper_gold` (`085692`/`088691`) across equity (`13874A`, `209742`, `239742`), WTI (`067651`), and VIX (`1170E1`).
   - When UST `043602`/`042601` carry `cot_structural_caveats` (basis arbitrage), cross-check unconfounded `134741` (3M SOFR) for pure front-end rate conviction and `098662` (USD Index) / `097741` (JPY) for FX carry-unwind stress.
   - Weigh CPS/QCEW revision noise against COT and `CCSA` lags; prefer forward `cross_venue_markets` (`venue_count`, `spread_pp`, `end_date` >=90d out) over near-settled or `expired_or_stale_contracts`, and flag `is_estimated == true` `upcoming_catalysts`.

## 3. Memo Output Structure
1. **Verdict & Conviction:** `Regime` (from `allowed_verdicts`), `Conviction` (`<= confidence_cap`), and a tagged 1-sentence Core Thesis.
2. **Transmission Snapshot:** 3-row Markdown table (`Policy & Rates`, `Credit & Plumbing`, `Labor & Cycle`) mapping Ground Truth vs. Market Pricing & Positioning vs. `transmission_states` State.
3. **Causal Synthesis:** 3 concise tagged bullets (`Labor Supply vs. Demand`, `Transmission & Confounders`, `Vintage & Pricing Gap` incorporating `historical_diff` when present) without repeating table figures.
4. **Falsification & Caveats:**
   - **Kill Criteria & Catalysts:** Anchored on verbatim `falsification_anchors` or directional regime transitions (zero invented prints).
   - **Why the Crowd Could Be Right:** Revision/odds risk; macro regime != equity market timing.
   - **Caveats & Attribution:** Echo EVERY `mandatory_disclosures` item (or active `cap_reasons`, `missing_core_series`, `stale_series`, `degraded_feeds`, `cot_structural_caveats`, `expired_or_stale_contracts`, `view_filtered`, `truncated_fields` on CLI JSON), `(date, source)` attributions, FRED/contract IDs, and 1-line non-advisory note.
   - **4-Line Footer:** `Regime:`, `Conviction:`, `Primary_Falsifier:` (verbatim anchor or directional transition), `Confounder_Status:` (active `mechanical_rule_confounder`, `cot_structural_caveats`, `expired_or_stale_contracts`, or `none`).
