# Macro Historical Thresholds & `level_band` Reference

Fourteen thresholded `fred_series` rows (13 series rules in `src/stats/macro_metrics.rs:classify_fred_level_band`: `SAHMREALTIME`, `ICSA`, `CCSA`, `BAMLH0A0HYM2`, `BAMLC0A0CM`, `DERIVED_HY_IG_SPREAD`, `NFCI`, `DFII10`, `T10Y2Y`/`T10Y3M`, `T5YIFR`, `DERIVED_SOFR_IORB_BPS`, `VIXCLS`, `DERIVED_VIX_VIX3M_RATIO`) carry a deterministic `level_band`; raw/plumbing series (`SOFR`, `IORB`, `VIX3M`, `WALCL`, `RRPONTSYD`, `WTREGEN`, `DERIVED_NET_LIQUIDITY`, and daily Treasury) omit `level_band` and surface liquidity state via `plumbing_summary.{rrp_buffer_depleted, net_liquidity_4w_band, tga_cadence}`. Always pair **absolute level (`level_band`) + 52w percentile (`pctl_52w`) + 4w/13w delta** so 52w percentiles never masquerade as historical distress.

## 1. Labor & Recession (Ground Truth)

| Series | `benign` | `watch_cooling` | `stressed` / `recession_trigger_active` | Sahm Cross-Check |
| :--- | :--- | :--- | :--- | :--- |
| **`SAHMREALTIME`** (`pp`) | `< 0.30` | `0.30 – 0.49` | `>= 0.50` (`recession_trigger_active`) | **Not a law of nature.** Check `labor_decomposition.status` (`sahm_active_unconfirmed_by_layoffs` vs. `sahm_active_layoff_confirmed`). |
| **`ICSA`** (`persons`) | `< 225k` | `225k – 300k` | `> 300k` (`stressed`; `>= 275k` confirms Sahm layoffs) | Separates layoff-driven demand destruction from labor-supply/re-entrant expansion. |
| **`CCSA`** (`persons`) | `< 1.80M` | `1.80M – 2.00M` | `> 2.00M` (`stressed`) | Flat `ICSA` + elevated `CCSA` (`>= 1.90M` or `>= 75th` pctl) triggers `low_hire_low_fire_freeze`. |

## 2. Credit & Financial Conditions

| Series | Loose / Tight Spread | `neutral` | `tighter_than_avg` / `stressed` / `distress` | Trap to Avoid |
| :--- | :--- | :--- | :--- | :--- |
| **`BAMLH0A0HYM2`** (HY OAS, `%`) | `< 3.50%` (`tight`) | `3.50% – 5.00%` | `> 5.00%` (`stressed`), `> 8.00%` (`distress`) | 95th 52w pctl near `3.5%` is margin widening, not credit stress. |
| **`BAMLC0A0CM`** (IG OAS, `%`) | `< 1.00%` (`tight`) | `1.00% – 1.50%` | `> 1.50%` (`stressed`), `> 2.50%` (`distress`) | Pair level with 13w widening velocity. |
| **`DERIVED_HY_IG_SPREAD`** (`%`) | `< 2.50%` (`tight`) | `2.50% – 4.00%` | `> 4.00%` (`stressed`) | Isolates junk/lower-tier credit pressure vs. IG. |
| **`NFCI`** (`index`) | `<= 0.00` (`loose`) | — | `0.00 – 0.50` (`tighter_than_avg`), `> 0.50` (`stressed`) | **Key trap:** Negative `NFCI` is `loose` regardless of 52w percentile. |

## 3. Rates, Curve, Inflation & Funding

| Series | Low / Dovish / Abundant | Neutral / Anchored | High / Restrictive / Stressed | Interpretation Note |
| :--- | :--- | :--- | :--- | :--- |
| **`DFII10`** (`%`) | `< 0.50%` (`accommodative`) | `0.50% – 2.00%` (`neutral`) | `> 2.00%` (`restrictive`), `> 2.50%` (`very_restrictive`) | High real yields tighten conditions and pressure long-duration assets. |
| **`T10Y2Y` / `T10Y3M`** (`%`) | `< 0.00%` (`inverted`) | `0.00% – 0.50%` (`flat`), `0.50% – 1.00%` (`normal`) | `> 1.00%` (`steep`) | Pair with 4w `yield_curve_states` (`bull_steepening`, `bear_flattening`, etc.). Inversions can persist 12–24m without recession. |
| **`T5YIFR`** (`%`) | `< 2.00%` (`disinflationary`) | `2.00% – 2.60%` (`anchored`) | `> 2.60%` (`unanchored_upside`) | Falling `T5YIFR` + hawkish Fed odds signals over-tightening fear. |
| **`DERIVED_SOFR_IORB_BPS`** (`bps`) | `<= 0` (`abundant`) | `> 0.0 to < 10.0` (`normal`) | `>= 10` (`funding_pressure`) | Repo/reserve tightness around tax dates or TGA builds. |

## 4. Liquidity Plumbing & Volatility / Positioning

| Series / Metric | Low / Complacent | Neutral / Normal | Stressed / Fearful | Interpretation Note |
| :--- | :--- | :--- | :--- | :--- |
| **`DERIVED_NET_LIQUIDITY`** (`USD bn`) | Expanding 4w/13w | Flat | Drain `<= -$150B` 4w | `WALCL - WTREGEN - RRPONTSYD`. When `RRPONTSYD < $100B`, `TREASURY_DAILY_TGA` builds hit bank reserves directly. |
| **`VIXCLS`** (`index`) | `< 15` (`complacent`) | `15 – 20` (`neutral`) | `> 20` (`elevated`), `> 30` (`panic`) | Zero-key Cboe CSV (FRED fallback). Compare vs. `1170E1` VIX COT. |
| **`DERIVED_VIX_VIX3M_RATIO`** (`ratio`) | `< 0.85` (`steep_contango`) | `0.85 to < 1.00` (`normal_contango`) | `>= 1.00` (`backwardation`) | `>= 1.00` triggers acute near-term stress flag. |
| **`cot_positioning`** (`pctl_52w`; CLI `cftc_macro_cot`) | `>= 90th` (crowded long) | `11th – 89th` | `<= 10th` (washed-out / short) | Honor `cot_structural_caveats`: discount UST 10Y/2Y basis-trade splits. |
| **`copper_gold`** (`positioning_spread_pp`) | `>= +10 pp` (`growth_favored`) | `-10 to +10 pp` (`balanced`, or when both triggers fire simultaneously) | `<= -10 pp` (`fear_favored`) | Also triggers on `>=70th` vs. `<=30th` 52w percentile splits. |
