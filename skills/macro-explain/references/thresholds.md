# Macro Historical Thresholds & Reference Ranges

Use these absolute-level anchors to prevent 52-week percentiles from exaggerating normal fluctuations into "extreme stress." Always pair **absolute level + 52w percentile + 4w/13w delta**.

## 1. Labor & Recession (Ground Truth)

| Series | Benign / Expansion | Watch / Cooling | Stress / Recessionary | Sahm-Style Cross-Check |
| :--- | :--- | :--- | :--- | :--- |
| **`SAHMREALTIME`** (`pp`) | `< 0.30 pp` | `0.30 – 0.49 pp` | `>= 0.50 pp` | **Empirical regularity, not a law of nature.** In July–Aug 2024 it crossed `0.50` (`0.57` peak) due to labor-supply growth without a recession. Always cross-check with `ICSA` to confirm actual layoffs. |
| **`ICSA`** (`persons`) | `< 225k` | `225k – 275k` | `> 300k` | `< 200k` is historically tight. Sustained rises above `250k–275k` confirm real layoff pressure rather than single-week seasonal/holiday noise. |
| **`CCSA`** (`persons`) | `< 1.80M` | `1.80M – 2.00M` | `> 2.00M` | Tracks hiring velocity / re-employment duration. Flat `ICSA` + rising `CCSA` (`<= 35th` vs. `>= 75th` pctl) triggers the `Labor freeze` divergence flag ("low-hire, low-fire" cooling before layoffs spike). |

## 2. Credit & Financial Conditions

| Series | Tight / Loose Conditions | Normal / Neutral | Stressed / Crisis | Interpretation Note |
| :--- | :--- | :--- | :--- | :--- |
| **`BAMLH0A0HYM2`** (HY OAS, `%`) | `< 3.50%` (Tight) | `3.50% – 5.00%` | `> 5.00%` (`> 8.00%` distress) | A 95th 52w pctl near `3.5%` is widening at the margin, not credit distress. |
| **`BAMLC0A0CM`** (IG OAS, `%`) | `< 1.00%` | `1.00% – 1.50%` | `> 1.50%` (`> 2.50%` distress) | Watch 13w widening velocity alongside absolute level. |
| **`DERIVED_HY_IG_SPREAD`** (`%`) | `< 2.50%` | `2.50% – 3.75%` | `> 4.00%` | `BAMLH0A0HYM2 - BAMLC0A0CM`; isolates lower-quality credit stress vs. investment grade. |
| **`NFCI`** (`index`) | `< 0.00` (Looser than avg) | `0.00` (Historical avg) | `> 0.00` (Tighter; `> +0.50` stressed) | **Key trap:** Negative values are still historically loose regardless of 52w percentile. |

## 3. Rates, Curve, Inflation & Funding

| Series | Low / Dovish / Abundant | Neutral / Anchored | High / Restrictive / Stressed | Interpretation Note |
| :--- | :--- | :--- | :--- | :--- |
| **`DFII10`** (10Y Real Yield, `%`) | `< 0.50%` | `0.50% – 1.75%` | `> 2.00%` (`> 2.50%` very restrictive) | High real yields tighten financial conditions and weigh on long-duration assets. |
| **`T10Y2Y` / `T10Y3M`** (`%`) | `< 0.00%` (Inverted) | `0.00% – 0.50%` (Flat) | `> 1.00%` (Steep) | Report the 4w `yield_curve_states` regime (`bull_steepening`, `bear_steepening`, `bull_flattening`, `bear_flattening`, `steepening`, `flattening`, `unchanged`). Inversions can persist 12–24m without recession (e.g., 2022–2024); *bull steepening* out of inversion often coincides with late-cycle easing pricing. |
| **`T5YIFR`** (5Y5Y Inflation, `%`) | `< 2.00%` (Disinflationary) | `2.00% – 2.50%` (Anchored) | `> 2.60%` (Unanchored upside) | Falling `T5YIFR` alongside hawkish Fed pricing signals market fear of over-tightening. |
| **`DERIVED_SOFR_IORB_BPS`** (`bps`) | `<= 0 bps` (Abundant reserves) | `1 – 5 bps` (Normal) | `>= 10 bps` (Funding pressure) | `(SOFR - IORB) * 100`. Spikes indicate repo/plumbing tightness, often around quarter-end, tax dates, or heavy TGA builds. Triggers `synthesis` credit-vs-funding flag at `>= 10 bps` (or `>= 85th` pctl) when HY OAS is `<= 20th` pctl. |

## 4. Liquidity Plumbing (Levels & Flows)

| Series | Direction to Watch | Interpretation Note |
| :--- | :--- | :--- |
| **`DERIVED_NET_LIQUIDITY`** (`USD bn`) | 4w / 13w delta (`WALCL - WTREGEN - RRPONTSYD`) | Weekly H.4.1 net reserve proxy. Focus on 4w/13w expansion vs. drain (e.g., `-$150B+` 4w drain) rather than static level alone. |
| **`TREASURY_DAILY_TGA`** / **`WTREGEN`** (`USD bn`) | Rising TGA drains reserves; falling TGA injects | `TREASURY_DAILY_TGA` (daily Treasury Fiscal Data) leads weekly FRED `WTREGEN`. Rapid rebuilds around tax dates or debt-ceiling resolutions tighten bank reserves. |
| **`RRPONTSYD`** (`USD bn`) | Cushion near `$0` vs. elevated | When ON RRP is near depleted (`< $100B`), TGA rebuilds and QT (`WALCL` runoff) hit bank reserves directly instead of draining RRP first. |
| **`WALCL`** (`USD bn`) / **`TREASURY_PUBLIC_DEBT`** (`USD tn`) | Multi-month trend | `WALCL` tracks Fed balance-sheet QT/QE pace; `TREASURY_PUBLIC_DEBT` provides fiscal supply context. |

## 5. Volatility & Cross-Asset Positioning

| Series / Metric | Complacent / Crowded Long | Neutral | Fearful / Washed Out | Interpretation Note |
| :--- | :--- | :--- | :--- | :--- |
| **`VIXCLS`** (Spot VIX, `index`) | `< 15` | `15 – 20` | `> 20` elevated; `> 30` panic | Sourced from Cboe daily CSV (zero-key) with FRED fallback. Compare Spot VIX against `1170E1` VIX Futures COT (`>= 75th` vs. `<= 25th` triggers volatility divergence). |
| **`DERIVED_VIX_VIX3M_RATIO`** (`ratio`) | `< 0.85` (Steep contango) | `0.85 – 0.99` (Normal contango) | `>= 1.00` (Backwardation / acute stress) | `VIXCLS / VIX3M` from Cboe daily CSVs (zero-key). Ratios `>= 1.00` trigger an `extreme_flags` backwardation alert, separating acute near-term panic from routine elevated Spot VIX. |
| **`cftc_macro_cot`** (`percentile_52w`) | `>= 90th` (Crowded long) | `11th – 89th` | `<= 10th` (Washed-out / short) | **Caveat:** Discount `fast_vs_slow_divergence_pp` on `UST 10Y NOTE` and `UST 2Y NOTE` due to structural cash-futures basis trades. Pair `209742` Nasdaq-100 vs. `239742` Russell 2000 for growth-vs.-cyclical crowding, and `134741` 3-Month SOFR against `implied_fed_path`. |
| **`copper_gold`** (`positioning_spread_pp`) | `>= +10 pp` (`growth_favored`) | `-10 to +10 pp` (`balanced`) | `<= -10 pp` (`fear_favored`; `< -15 pp` strong fear) | Rust `stance` also triggers `growth_favored` when Copper `>= 70th` & Gold `<= 30th` pctl, and `fear_favored` when Copper `<= 30th` & Gold `>= 70th` pctl. Pair with Copper's standalone 52w percentile. |
