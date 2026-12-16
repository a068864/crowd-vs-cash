---
name: macro-regime
description: >-
  Diagnose US macro regimes, COT positioning, plumbing, and labor supply-vs-demand
  via `get_macro_regime` (`cvc macro --json`) using Sahm's framework, writing a memo
  to `~/cvc/YYYY-MM-DD/<report-slug>.md`.
---

# Macro Regime (`crowd-vs-cash`)

Save memo to `~/cvc/YYYY-MM-DD/<report-slug>.md` before replying; follow `AGENTS.md`.

## 1. Local-First Isolation, Recovery & Units

* **Local-First Isolation:** Call `get_macro_regime` (or `cvc macro --json`) before web search. On `isError: true`, call `sync_ticker(include_macro=true)` omitting `ticker` (macro-only; `watch=true` to enroll `tracked_tickers`) or retry `allow_stale=true` disclosing `is_stale`/`cache_age_hours`.
* **Recovery:** Gate on `confidence_cap`, `cap_reasons`, `degraded_feeds`, `missing_core_series`, `real_economy_data_available`. Recover `view_filtered`/`truncated_fields` via `section="all"` or `"fred"`, `"cot"`, `"odds"`, `"news"`, `"flags"` + `diff` (`"7d"`, `"30d"`).
* **Tags & Units:** `[CONFIRMED: <series_id | contract_id | COT code | FRED | COT | Polymarket | Kalshi>]` (`<series_id> missing` only for `missing_core_series`), `[ESTIMATED: <formula>]`, `[INFERRED: <reasoning>]`. Units: `pp`, `bps`, `%`; cadence: `4w`, `52w pctl` (never `"annual percentile"`), `YYYY-MM-DD`, `daily`/`weekly_fallback`, `7d`, `30d`.

## 2. Regime Selection

Rust emits `allowed_verdicts`, `quant_prior_regime`, `confidence_cap`, `transmission_states`, `plumbing_summary`, `copper_gold`, `labor_decomposition`. Copy `Regime` verbatim from `allowed_verdicts`; enforce `Conviction <= confidence_cap`. Adopt `Layoff-Confirmed Cooling` directly when `sahm_active_layoff_confirmed`.

* **Prior & Conflict Guard:** Verify `quant_prior_regime` against `transmission_states`, `plumbing_summary`, `cot_structural_caveats`, `expired_or_stale_contracts`, `macro_headlines`. If `conflicting_macro_transmission_signals` is in `active_warnings`/`cap_reasons`, `confidence_cap` is `<= Moderate`—pin `Primary_Falsifier:` to that leg. If `real_economy_data_available == false`, cap `Low` and anchor on `VIXCLS`, `TREASURY_DAILY_TGA`, COT, `copper_gold`, odds.

## 3. Second-Level Analytical Interpretation

* **Sahm Confounders:** Treat Sahm as causal, not mechanical. `sahm_active_unconfirmed_by_layoffs` (`SAHMREALTIME >= 0.50`, contained `ICSA`) can reflect labor-supply entrants, unlike `low_hire_low_fire_freeze` (low `ICSA`, high `CCSA`) or `sahm_active_layoff_confirmed`.
* **Band & Plumbing:** Anchor `pctl_52w` to `fred_series` `band`—never call `band` in `{loose, tight, benign}` stressed. `tga_cadence`: `daily` (`TREASURY_DAILY_TGA`) vs. `weekly_fallback` (`WTREGEN` in `DERIVED_NET_LIQUIDITY`, misses intra-week drains). When `rrp_buffer_depleted == true`, TGA rebuilds drain reserves directly.
* **UST COT Basis:** When `cot_structural_caveats` flags 10Y (`043602`) or 2Y (`042601`), discount `fast_vs_slow_pp` (basis-trade inflation); cross-check 3M SOFR (`134741`), USD/JPY (`098662`, `097741`), `copper_gold` (`085692`, `088691`), equities (`13874A`), WTI (`067651`), VIX (`1170E1`).
* **Lags & Odds:** Contrast monthly CPS/QCEW vs. weekly `ICSA`/`CCSA` and Tuesday COT. On `cross_venue_markets`, cite `venue_count`, `spread_pp`, `end_date`; drop `expired_or_stale_contracts`; flag `upcoming_catalysts` (`is_estimated == true`). Log `macro_headlines` as `(date, source)` without echoing digits.

## 4. Memo Structure

1. `### Verdict & Conviction` — `**Regime:** <allowed_verdicts>` | `**Conviction:** <level>` + `**Core Thesis:**` (1–2 sentences).
2. `### Transmission Snapshot` — 3-row table (`**Policy & Rates**`, `**Credit & Plumbing**`, `**Labor & Cycle**`; cols: `Ground Truth`, `Market Pricing & Positioning`, `State`), 3–4 metrics/cell (`4w`, `52w pctl`, `YYYY-MM-DD`, IDs).
3. `### Causal Synthesis` — 3 bullets (`* **Labor Supply vs. Demand:**`, `* **Transmission & Confounders:**`, `* **Vintage & Pricing Gap:**` + `historical_diff`), 1–3 causal sentences each.
4. `### Falsification & Caveats` — `* **Kill Criteria & Catalysts:**` (`falsification_anchors`, `upcoming_catalysts`), `* **Why the Crowd Could Be Right:**` (1–3 sentences), `* **Caveats & Attribution:**` (echo `active_warnings` verbatim, `(date, source)`, primary IDs, disclaimer), footer `Primary_Falsifier:` / `Confounder_Status:`.
