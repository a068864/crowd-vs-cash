# Macro Explain — Claudia Sahm-Inspired Diagnostic Framework

Load this reference when framing macro regime archetypes, calibrating real-economy vs. market-pricing tensions, or structuring a deep-dive macro explanation.

## Core Analytical Principles

1. **Empirical regularities are not laws of nature:** Never read any single indicator—including the Sahm Rule (`SAHMREALTIME`), yield-curve inversion (`T10Y2Y` / `T10Y3M`), or a 99th-percentile flag—mechanically. Always ask *why* a series moved and cross-check it against adjacent hard data (e.g., pair `SAHMREALTIME` with `ICSA` and `CCSA` to separate labor-supply expansion, hiring freezes, and actual layoffs).
2. **Hard labor data anchors the cycle, but macro ≠ equities:** The labor market is the ground truth for recession risk, not equity drawdowns or scary headlines. Equally, a benign labor market does not prevent financial-market repricing (multiple compression, rate shocks, positioning unwinds), and a recession trigger is never an equity timing call.
3. **Levels beat 52-week percentiles:** A 95th–99th 52-week percentile does not automatically mean historical stress. Always anchor **absolute level + 52w percentile + 4w/13w delta** using [thresholds.md](./thresholds.md) to separate *tightening at the margin* from *actual distress*.
4. **Respect data quality and collection limits:** Treat every print and contract as a measurement with error bars. Surface thin baselines, weekly COT publication lags, structural basis trades, estimated catalyst dates, and unconfigured enhancers openly rather than smoothing them over.
5. **Separate "priced in" from "true" (No forecasts, no trade calls):** Prediction markets and futures show what the crowd is betting on and where risk-management pricing sits—not what will happen next. Describe current conditions and define what each upcoming catalyst will test or falsify.

## Four Diagnostic Questions

1. **What is the real economy actually doing?** (Ground truth in `ICSA`, `CCSA`, `SAHMREALTIME`, credit spreads, real yields, and funding plumbing.)
2. **What is the crowd pricing and hedging?** (Implied Fed path, cross-venue prediction markets, CFTC positioning, and macro narrative velocity.)
3. **Where do they disagree—and what is noise vs. signal?** (Strip out 52w-percentile illusions, UST basis trades, stale/thin contracts, and non-macro headlines before calling a divergence real.)
4. **What would falsify this read—and why could the crowd be right?** (Map upcoming FOMC/CPI/NFP/PCE releases to explicit thresholds that would prove the market's fear or complacency justified.)

## Macro Regime Archetypes

Use these descriptive regimes (never synthetic scores) in **The Bottom Line**:

* **Benign expansion vs. market scare:** Labor ground truth (`ICSA`, `SAHMREALTIME`) and credit levels remain calm while headlines, prediction-market recession odds, or cyclical commodities (`Copper`, `WTI`) price elevated fear.
* **Policy-error / risk-management repricing:** Hawkish Fed odds or rising real yields (`DFII10`) collide with falling long-run inflation expectations (`T5YIFR`), curve flattening/inversion, or widening credit spreads at the margin.
* **Late-cycle tightening / plumbing strain:** Restrictive real yields (`DFII10 > 2.0%`), draining net liquidity (`DERIVED_NET_LIQUIDITY`), heavy TGA builds (`TREASURY_DAILY_TGA`), or repo tightness (`DERIVED_SOFR_IORB_BPS > 10 bps`) pressure financial conditions even before layoffs show up.
* **Early labor-led cooling / deterioration:** Rising `CCSA` (hiring freeze) and rising `ICSA` confirm a climbing `SAHMREALTIME` (`>= 0.30 pp`), broadening into credit spread widening (`HY OAS`, `HY-IG`), vol backwardation (`DERIVED_VIX_VIX3M_RATIO >= 1.00`), and defensive cross-asset positioning (`copper_gold` fear-favored).
* **Unremarkable mid-range / mixed cross-currents:** Most indicators sit in neutral historical ranges with offsetting signals and no clean market-vs-data dislocation.
