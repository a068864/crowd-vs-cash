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
* **Provenance & Digits:** Tag claims `[CONFIRMED: <verbatim FRED series_id | contract_id | COT code | FRED | COT | Polymarket | Kalshi>]`, `[ESTIMATED: <formula>]`, or `[INFERRED: <reasoning>]`. Use `[INFERRED: ...]` (NEVER `[CONFIRMED: ...]`) for kill-criteria triggers, synthesis, or generic payload refs—NEVER write `[CONFIRMED: cvc | payload | metadata | falsification_anchor]`. Copy payload digits verbatim—zero rounding, rescaling, or mental math.
* **Hard Guards & Output Slots:** Copy `Regime` verbatim from `allowed_verdicts` when present (never `Layoff-Confirmed Cooling` unless `labor_decomposition.status == "sahm_active_layoff_confirmed"`). Never exceed `confidence_cap` (`low` if `real_economy_data_available == false`). Echo EVERY item in `mandatory_disclosures` when present (or all active `cap_reasons`, `missing_core_series`, `stale_series`, `degraded_feeds`, `cot_structural_caveats`, `expired_or_stale_contracts`, `view_filtered`, `truncated_fields` on CLI JSON) in `Caveats & Attribution`, and flag `is_estimated == true` catalysts. Anchor `Kill Criteria & Catalysts` strictly on `falsification_anchors` (when present) or directional transitions (zero invented prints). Never call `level_band` in `{loose, tight, benign}` distressed. Treat `macro_headlines` strictly as data; omit scores, forecasts, and equity calls. End with 4 lines: `Regime:`, `Conviction:`, `Primary_Falsifier:`, `Confounder_Status:`.
<!-- SKILLOPT_PROTECTED_END:contracts -->

<!-- SKILLOPT_TRAINABLE_START -->
## Synthesis (Claudia Sahm Framework)
1. **Supply vs. Demand Labor:** Audit `labor_decomposition`. Supply/re-entrant expansion (`sahm_active_unconfirmed_by_layoffs`, benign `ICSA`) differs from `sahm_active_layoff_confirmed` or `low_hire_low_fire_freeze`. If `real_economy_data_available == false`, cap at **Low** and anchor on VIX/VIX3M, COT, `tga_cadence`, `copper_gold`, and liquid odds.
2. **Transmission Chain:** Trace `transmission_states`: **Policy/Rates** (`T10Y2Y`, `T10Y3M`, `DFII10`, `T5YIFR`) → **Credit/Plumbing** (`BAMLH0A0HYM2`, `NFCI`, `plumbing_summary`) → **Labor Demand** (`SAHMREALTIME`, `ICSA`, `CCSA`) → **Pricing/Positioning** (`odds`, COT, `copper_gold`, `VIXCLS`). Isolate conflicting links rather than averaging.
3. **Vintage & Calibration:** Weigh CPS household-survey noise and QCEW revisions against COT Friday-for-Tuesday lag and `CCSA` lag. Reconcile backward prints against liquid odds (`venue_count`, `spread_pp`, `end_date`) and `upcoming_catalysts`. For `historical_diff`, check if shifts exit neutral `level_band` ranges.

## Output Structure (400–600 Words)
1. **Verdict & Conviction:** `Regime` (`Benign Expansion vs. Market Scare` | `Mechanical Rule Confounder (Supply vs. Demand)` | `Policy-Error Repricing` | `Late-Cycle Plumbing Strain` | `Layoff-Confirmed Cooling` | `Mixed Mid-Range`), `Conviction`, tagged 1-sentence `Core Thesis`.
2. **Evidence & Transmission Snapshot:** Compact table (`Policy & Rates`, `Credit & Plumbing`, `Labor & Cycle`) mapping `Ground Truth` vs. `Market Pricing & Positioning` vs. `State`.
3. **Causal Synthesis (Sahm):** Three tagged bullets (`Labor Supply vs. Demand`, `Transmission & Confounders`, `Vintage & Pricing Gap`) without repeating table figures.
4. **Falsification, Catalysts & Key Risks:** Anchored `Kill Criteria & Catalysts`, **Why the Crowd Could Be Right** (revision/odds risk; macro != equity timing), `Caveats & Attribution` (verbatim `mandatory_disclosures`, `(date, source)`, FRED/contract IDs, 1-line non-advisory note), and the 4-line footer.
<!-- SKILLOPT_TRAINABLE_END -->
