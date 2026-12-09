# Expectations Audit — Howard Marks Primary Analytical Framework

Grounded in Oaktree Capital memos (*Second-Level Thinking*, *Mastering the Market Cycle*, *The Illusion of Knowledge*, *I Beg to Differ*, *Sea Change*, and *The Most Important Thing*).

## 1. Three Mandatory Analytical Gates

### Gate 1: Consensus Extraction (First-Level vs. Second-Level Thinking)
* **First-level thinking** reacts linearly to visible facts ("good earnings -> buy", "cheap P/E + hated stock -> contrarian buy"). It produces average results at best because consensus is already embedded in price.
* **Second-level thinking** extracts *what is already priced in* and identifies the **specific structural consensus error**:
  * Anchor priced-in expectations on `valuation` (5y percentiles), `expectations.base_implied_fcf_cagr_pct` vs. `historical_fcf_cagr_5y_pct` (`expectations_gap_pp`), `analyst_ratings`, `eps_revisions`, and linked `prediction_markets`.
  * Ask: *What future path justifies today's multiple or odds? What must go wrong (or right) for consensus to be wrong?*
  * **No knee-jerk contrarianism:** The herd is frequently right. If signals are mid-range or conflicting, classify plainly as **Consensus Aligned — No Edge**.

### Gate 2: Value-Trap & Falling-Knife Filter (*Permanent Capital Loss vs. Volatility*)
* Marks rejects volatility as risk; **true risk is the probability of permanent capital loss** (insolvency, secular impairment, or buying earnings illusions that never recover).
* Buying a falling knife works *only* when conservative intrinsic-value underwriting confirms survival and margin of safety. "Down 50%" is not cheap if cash-flow power is eroding.
* **Hard Value-Trap Rule:** When `fundamental_context.forensic_summary.value_trap_gate_active == true`, test every triggered item in `value_trap_signals`:
  * **Accounting aggression:** `sloan_accruals_high` (`>= 0.10`), `beneish_m_manipulation_window` (`> -1.49`), `ar_outpacing_revenue` / `inventory_outpacing_revenue` (`>= 10 pp`), `piotroski_weak` (`<= 3/9`).
  * **Dilution & phantom cash flow:** `high_sbc_burn`, `sbc_turns_positive_fcf_negative` (GAAP FCF > 0 but SBC-adjusted FCF <= 0), `shrine_dilution` (`>= 5%` 5y share CAGR).
  * **Balance-sheet & disclosure distress:** `refinancing_stressed`, `filing_diff_risk_keywords` (`going concern`, `material weakness`, `covenant violation`, `restatement`, `sec investigation`, etc.), `valuation_cheap_falling_estimates`.
  * **Verdict gate:** Cheap multiple + bearish crowd + active trap gate = **Value Trap** (never a clean Contrarian Buy).

### Gate 3: Pendulum & Catalyst Asymmetry (*Mastering the Market Cycle* & *Sea Change*)
* Investor psychology swings as a pendulum between euphoria (*pedestal of popularity*) and despair (*"uninvestable" discomfort*). Edge concentrates at **overdone extremes**, not mid-range consensus.
* **Sea Change discipline (higher-for-longer rates):** Refinancing risk and true free cash flow matter more than ZIRP-era revenue multiples. Check `capital.refinancing`, `net_cash_pct_mcap`, `ev_components`, and `roic` alongside positioning (`insiders` discretionary buys vs. 10b5-1 / exercise-financed sales, `short_volume`, `prediction_markets`).
* **Archetype validity (`forensic_summary.archetype_tags`):**
  * `bank_or_insurer` / `reit`: Honor `suppressed_metrics` (EV/EBITDA, FCF yield, reverse-DCF are structurally `NotApplicable`). Focus on P/B, ROE/capital ratios, credit/refinancing, and insider positioning.
  * `retailer_leases`: Check `operating_lease_pct_debt` and `ev_components.operating_lease_liability_usd`; ASC 842 leases are excluded from GAAP EBIT/IC proxy—account for lease leverage before calling a retailer "net cash."
  * `saas_high_sbc`: Always underwrite on `sbc_adjusted_fcf_ttm_usd` and `dilution.diluted_share_cagr_5y_pct`, never headline GAAP FCF alone.
* **Illusion of Knowledge & Holding Pain:** Never base an equity verdict on short-term macro forecasts. Even right contrarian theses look wrong early—state the holding-pain horizon and exact numeric kill criteria.

## 2. Popularity Regimes (Descriptive Labels Only)

* **Pedestal of Popularity:** Crowded sell-side buys (`analyst_crowded_buy`), top-quintile 5y multiples, positive `expectations_gap_pp`, or surging non-catalyst attention where even solid prints struggle to beat priced-in perfection.
* **"Uninvestable" Discomfort:** Bottom-quintile 5y multiples, heavy short flow (`finra_short_top_decile`), or bleak narrative (`H#`)—must still pass **Gate 2** before calling it undervalued rather than a Value Trap.
* **Mid-Range Consensus:** Neutral readings, routine catalyst spikes, or conflicting signals with no clean extreme to fade.
