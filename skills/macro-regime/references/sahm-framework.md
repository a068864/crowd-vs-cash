# Macro Regime — Claudia Sahm Primary Empirical Framework

Grounded in Claudia Sahm's original Sahm Rule work and 2023–2026 *Stay-at-Home Macro* analyses on why mechanical recession rules misfire under structural labor-supply shifts, survey divergences, and benchmark revisions.

## 1. Three Mandatory Analytical Gates

### Gate 1: Supply vs. Demand Labor Decomposition
* **Empirical regularity, not a law of nature:** The Sahm Rule (`SAHMREALTIME >= 0.50 pp`) was built as an automatic fiscal stabilizer, not a physical law. In mid-2024 it crossed `0.50 pp` (`0.57` peak) without a recession because unemployment rose from **labor-supply expansion** (immigration and labor-force re-entrants/new entrants in the CPS household survey) rather than reflexive **demand destruction** (mass layoffs).
* **Mandatory decomposition (`labor_decomposition`; CLI JSON `macro_diagnostics.labor_decomposition`):**
  * **`sahm_active_unconfirmed_by_layoffs`:** `SAHMREALTIME >= 0.50 pp` while `ICSA < 275k` (or `ICSA` unavailable). Never call a mechanical recession—flag the `mechanical_rule_confounder` and test whether hiring/hours/claims stay intact.
  * **`sahm_active_layoff_confirmed`:** `SAHMREALTIME >= 0.50 pp` AND `ICSA >= 275k` — confirms job-loser layoffs and reflexive income/spending risk.
  * **`low_hire_low_fire_freeze`:** Benign `ICSA` (`< 225k` or `<= 35th` pctl) paired with elevated `CCSA` (`>= 1.90M` or `>= 75th` pctl) — employers have slowed hiring without triggering mass layoffs (the 2025–2026 equilibrium).
  * **`cooling_watch` / `benign_expansion` / `unavailable`:** Always surface `"unavailable"` honestly when `FRED_API_KEY` is inactive.

### Gate 2: Causal Transmission Chain
Trace `transmission_states` (`policy_and_rates`, `credit_and_plumbing`, `labor_demand`, `market_pricing_vs_data`; CLI JSON `macro_diagnostics.transmission_chain`) sequentially instead of reading isolated indicators:
1. **Policy & Rates:** Yield curve (`T10Y2Y`, `T10Y3M`, 4w `yield_curve_states` on CLI JSON), real rates (`DFII10`), and long-run inflation expectations (`T5YIFR`). Remember inversions can persist 12–24 months without recession; *bull steepening* out of inversion often signals late-cycle easing pricing.
2. **Credit & Financial Plumbing:** `BAMLH0A0HYM2` (HY OAS), `BAMLC0A0CM` (IG OAS), `DERIVED_HY_IG_SPREAD`, `NFCI`, `DERIVED_SOFR_IORB_BPS`, `DERIVED_NET_LIQUIDITY`, and `plumbing_summary.{rrp_buffer_depleted, net_liquidity_4w_band, tga_cadence}` (CLI `TREASURY_DAILY_TGA` / `RRPONTSYD`). When ON RRP is near depleted (`< $100B`, `rrp_buffer_depleted == true`), TGA rebuilds and QT drain bank reserves directly.
3. **Labor Demand:** `ICSA`, `CCSA`, `SAHMREALTIME`. Check whether restrictive rates/plumbing have actually transmitted into layoffs or remain blocked/lagged.
4. **Market Pricing vs. Data:** Reconcile `odds.{implied_fed_path, cross_venue_markets, contracts}`, `cot_positioning`, `copper_gold`, and `VIXCLS`/`DERIVED_VIX_VIX3M_RATIO` against stages 1–3.
* **Levels beat 52w percentiles:** Always read `fred_series[*].level_band` before interpreting `pctl_52w`.
* **Structural COT filter:** Honor `cot_structural_caveats`—discount `UST 10Y` / `2Y` fast-vs-slow splits as cash-futures basis trades.

### Gate 3: Data Vintage, Survey Noise & Cross-Market Calibration
* **Survey divergence & revisions:** CPS household survey unemployment (which feeds `SAHMREALTIME`) has higher monthly sampling noise and population-control sensitivity than establishment payrolls, while QCEW and annual benchmark revisions can materially rewrite real-time trends.
* **Vintage & lags:** Weekly CFTC COT publishes Fridays for Tuesday positions (normal 3–10d lag); `CCSA` carries a ~12d publication lag; `SAHMREALTIME` dates monthly prints to the 1st of the reference month.
* **Forward vs. backward calibration:** When liquid Kalshi/Polymarket odds (`odds.cross_venue_markets`) diverge from backward-looking FRED prints, state explicitly what forward information or revision risk the market could be pricing—and anchor falsification to `upcoming_catalysts`.
* **Macro ≠ equities:** Benign labor data does not preclude equity multiple compression or positioning unwinds, and a recession trigger is never an equity timing call.

## 2. Descriptive Regime Labels (Zero Synthetic Scores)

* **Benign Expansion vs. Market Scare:** Calm labor (`ICSA`, `SAHMREALTIME`) and tight/loose credit (`HY OAS`, `NFCI`) while headlines, recession odds, or cyclicals (`Copper`, `WTI`) price fear.
* **Mechanical Rule Confounder (Supply vs. Demand):** `SAHMREALTIME >= 0.50 pp` and/or curve inversion without layoff confirmation (`ICSA < 275k`) or credit distress—classic supply/structural misfire test.
* **Policy-Error / Risk-Management Repricing:** Hawkish Fed odds or restrictive real yields (`DFII10 > 2.0%`) colliding with falling `T5YIFR`, curve flattening/inversion, or widening spreads at the margin.
* **Late-Cycle Plumbing Strain:** Restrictive `DFII10`, draining `DERIVED_NET_LIQUIDITY`, heavy `TGA` builds, or `DERIVED_SOFR_IORB_BPS >= 10 bps` pressuring funding ahead of labor weakness.
* **Layoff-Confirmed Cooling:** Rising `ICSA` (`>= 275k`) + rising `CCSA` confirming `SAHMREALTIME >= 0.50 pp`, widening credit spreads, and `VIX/VIX3M >= 1.00` backwardation.
* **Mixed Mid-Range:** Neutral historical bands with offsetting signals and no clean divergence.
