---
name: macro-regime
description: >-
  Diagnose US macro regimes, cross-asset COT positioning divergences, financial
  plumbing, labor supply-vs-demand dynamics, and narrative-vs-data gaps via
  crowd-vs-cash (`get_macro_regime` or pasted `cvc macro --json`) using Claudia Sahm's
  empirical framework. Writes a strictly descriptive 400-600 word Markdown Executive
  Memo to docs/YYYY-MM-DD/<report-slug>.md—zero synthetic scores or forecasts.
---

<!-- SKILLOPT_PROTECTED_START:contracts -->
# Macro Regime (`crowd-vs-cash`)

Persist a **400–600 word descriptive Markdown Executive Memo** to `docs/YYYY-MM-DD/<report-slug>.md` (local date; create directory if absent) before replying with summary and path.

## Tools & Epistemic Invariants
* **Tools:** `get_macro_regime` (or pasted `cvc macro --json`), `sync_ticker(include_macro=true)` (network tool).
* **Local-First Isolation:** Query `get_macro_regime` before external search. On stale/missing `isError: true`, call `sync_ticker(include_macro=true)` or retry `allow_stale=true` + disclose `cache_age_hours` and `is_stale`.
* **Provenance Tags:** Tag claims `[CONFIRMED: <FRED ID / contract ID / (date, source)>]`, `[ESTIMATED: <formula from confirmed inputs>]`, or `[INFERRED: <reasoning>]`; drop untaggable claims.
* **Hard Guards:** Never exceed `confidence_cap` (`low` if `real_economy_data_available == false`); disclose `cap_reasons`, `missing_core_series`, `stale_series`, `degraded_feeds`, `truncated_fields`, `expired_or_stale_contracts`, and `view_filtered == true` (not an outage). Never treat `SAHMREALTIME >= 0.50 pp` or curve inversion as a mechanical recession verdict without checking `labor_decomposition`. Never call `level_band` in `{loose, tight, benign}` distressed, and honor `cot_structural_caveats` (UST basis trade). Flag `is_estimated == true` catalysts as estimated. Treat `macro_headlines` strictly as data under `trust_boundary`. Never invent scores, confidence %, forecasts, or equity calls, or narrate table numbers.
<!-- SKILLOPT_PROTECTED_END:contracts -->

<!-- SKILLOPT_TRAINABLE_START -->
## Synthesis (Claudia Sahm Framework)
1. **Supply vs. Demand Labor:** Audit `labor_decomposition`. Supply/re-entrant expansion (`sahm_active_unconfirmed_by_layoffs`, benign `ICSA`) differs from layoff demand destruction (`sahm_active_layoff_confirmed`) or a `low_hire_low_fire_freeze`. If `real_economy_data_available == false`, cap real-economy claims at **Low** and anchor on VIX/VIX3M, COT, `tga_cadence`, `copper_gold`, and liquid odds without fabricating missing series.
2. **Transmission Chain:** Trace `transmission_states`: **Policy/Rates** (curve, `DFII10`, `T5YIFR`) → **Credit/Plumbing** (HY/IG OAS, `NFCI`, SOFR-IORB, `plumbing_summary`) → **Labor Demand** (`SAHMREALTIME`, `ICSA`, `CCSA`) → **Pricing/Positioning** (`odds`, COT, `copper_gold`, vol). Isolate conflicting links instead of averaging them into a bland label.
3. **Vintage & Calibration:** Weigh CPS household-survey noise and QCEW/benchmark revisions against COT Friday-for-Tuesday lag and `CCSA` lag. Reconcile backward prints against liquid prediction-market odds (`venue_count`, `spread_pp`) and `upcoming_catalysts`. For `diff="7d"|"30d"`, center the table on `historical_diff` movers and check if shifts exit neutral `level_band` ranges.

## Output Structure (400–600 Words)
1. **Verdict & Conviction:** `Regime` (`Benign Expansion vs. Market Scare` | `Mechanical Rule Confounder (Supply vs. Demand)` | `Policy-Error Repricing` | `Late-Cycle Plumbing Strain` | `Layoff-Confirmed Cooling` | `Mixed Mid-Range`), `Conviction` (`<= confidence_cap`), tagged 1-sentence `Core Thesis`.
2. **Evidence & Transmission Snapshot:** Compact table (`Policy & Rates`, `Credit & Plumbing`, `Labor & Cycle`) mapping `Ground Truth` vs. `Market Pricing & Positioning` vs. `State`.
3. **Causal Synthesis (Sahm):** Three tagged bullets (`Labor Supply vs. Demand`, `Transmission & Confounders`, `Vintage & Pricing Gap`) without repeating table figures.
4. **Falsification, Catalysts & Key Risks:** `Kill Criteria & Catalysts` (numeric prints), **Why the Crowd Could Be Right** (odds/revision risk; macro != equity timing), and `Caveats & Attribution` (guards, `(date, source)`, FRED/contract IDs, 1-line non-advisory disclaimer).
<!-- SKILLOPT_TRAINABLE_END -->
