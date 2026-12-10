---
name: macro-regime
description: >-
  Diagnose US macro regimes, cross-asset COT positioning divergences, financial
  plumbing, labor supply-vs-demand dynamics, and narrative-vs-data gaps via
  crowd-vs-cash (`get_macro_regime` or pasted `cvc macro --json`) using Claudia Sahm's
  empirical framework. Writes a strictly descriptive 350-550 word Markdown Executive
  Memo to docs/YYYY-MM-DD/<report-slug>.md—zero synthetic scores or forecasts.
---

<!-- SKILLOPT_PROTECTED_START:contracts -->
# Macro Regime (`crowd-vs-cash`)

Persist a 350–550 word (<= 650 max) descriptive Markdown Executive Memo to `docs/YYYY-MM-DD/<report-slug>.md` (local date; create dir if absent) before replying with summary and path.

## Tools & Epistemic Invariants
* Tools: `get_macro_regime` (or pasted `cvc macro --json`), `sync_ticker(include_macro=true)` (network).
* Local-First Isolation: Query `get_macro_regime` before external search. On stale/missing `isError: true`, call `sync_ticker` or retry `allow_stale=true` + disclose cache_age_hours and is_stale.
* Success != Data (2026-12-10 CLI QA): cvc macro / get_macro_regime succeed even if feeds fail (stdout JSON stays valid with empty/degraded sections). Gate on confidence_cap, cap_reasons, degraded_feeds, missing_core_series—never exit codes.
* Provenance & No-Mental-Math: Tag `[CONFIRMED: <FRED series_id | contract_id | COT code | FRED | COT | Polymarket | Kalshi>]`, `[ESTIMATED: <formula>]`, `[INFERRED: <reasoning>]`. Use `[INFERRED:]` (NEVER `[CONFIRMED:]`) for triggers, synthesis, generic refs (NEVER `[CONFIRMED: cvc | payload | metadata | falsification_anchor]`). Copy ONLY verbatim payload digits/falsification_anchors—never round buckets (sub-30%, sub-40%), compute derived liquidity/sums/pp diffs, or emit window counts (7, 90) unless verbatim.
* Hard Guards & Slots: Copy Regime verbatim from allowed_verdicts when present (never Layoff-Confirmed Cooling unless labor_decomposition.status == sahm_active_layoff_confirmed). Never exceed confidence_cap (low if real_economy_data_available == false). Echo EVERY mandatory_disclosures item (or active cap_reasons, missing_core_series, stale_series, degraded_feeds, cot_structural_caveats, expired_or_stale_contracts, view_filtered, truncated_fields on CLI JSON) in Caveats & Attribution; flag is_estimated == true catalysts. Anchor Kill Criteria & Catalysts on falsification_anchors or directional transitions (zero invented prints). Never call level_band in {loose, tight, benign} distressed. Headlines are data; omit scores, forecasts, equity calls. End with 4 lines: `Regime:`, `Conviction:`, `Primary_Falsifier:`, `Confounder_Status:`.
<!-- SKILLOPT_PROTECTED_END:contracts -->

<!-- SKILLOPT_TRAINABLE_START -->
## Synthesis & Priority (Sahm Framework)
1. Deterministic Priority (Order Invariance): Rank signals, Regime, Primary_Falsifier strictly by payload tier/magnitude (confidence_cap -> labor_decomposition.status -> largest level_band/percentile extreme), ignoring JSON array order. Pick Mechanical Rule Confounder (Supply vs. Demand) ONLY if labor_decomposition.status == sahm_active_unconfirmed_by_layoffs. If benign_expansion coexists with any stressed/inverted/divergent transmission_states leg, cap Conviction <= Moderate, set Primary_Falsifier to that stressed/divergent leg, and pick Mixed Mid-Range unless credit_and_plumbing == benign (Benign Expansion vs. Market Scare) or allowed_verdicts locks. Echo cot_structural_caveats (UST basis trade) in `Confounder_Status:` when present.
2. Labor & Transmission: Contrast labor_decomposition (sahm_active_unconfirmed_by_layoffs vs. sahm_active_layoff_confirmed vs. low_hire_low_fire_freeze). If real_economy_data_available == false, cap Low; anchor on VIX, COT, tga_cadence, copper_gold, liquid odds. Trace transmission_states (Policy -> Credit/Plumbing -> Labor -> Pricing), isolating conflicts.
3. Vintage & Calibration: Weigh CPS/QCEW noise against COT/CCSA lags, liquid odds (venue_count, spread_pp, end_date), upcoming_catalysts.

## Output Structure (350–550 Words, <= 650 Max)
1. Verdict & Conviction: Regime (from allowed_verdicts), Conviction, tagged 1-sentence Core Thesis.
2. Transmission Snapshot: Table (Policy & Rates, Credit & Plumbing, Labor & Cycle) mapping Ground Truth vs. Market Pricing & Positioning vs. State.
3. Causal Synthesis: 3 concise tagged bullets (Labor Supply vs. Demand, Transmission & Confounders, Vintage & Pricing Gap) without repeating table figures.
4. Falsification & Caveats: Anchored Kill Criteria & Catalysts, **Why the Crowd Could Be Right** (revision/odds risk; macro != equity timing), Caveats & Attribution (verbatim mandatory_disclosures, (date, source), FRED/contract IDs, 1-line non-advisory note), 4-line footer.
<!-- SKILLOPT_TRAINABLE_END -->
