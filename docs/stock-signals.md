# Stock Signals, Flags & Calculation Reference

> Generated from code inspection of `src/stats/`, `src/service/dossier.rs`, `src/service/models.rs`, and `src/db/repo/models.rs` (excluding macro-only regime synthesis flags unless referenced by equity inputs).

---

## Table of Contents

1. [Shared Primitives, Constants & Issuer Archetypes](#1-shared-primitives-constants--issuer-archetypes)
2. [All 44 Stock Empirical Flags (`EmpiricalFlag`)](#2-all-44-stock-empirical-flags-empiricalflag)
3. [Top-Level Regimes, Forensic Gates, Triage & Completeness](#3-top-level-regimes-forensic-gates-triage--completeness)
4. [Crowd Attention Signals](#4-crowd-attention-signals)
5. [Hard Positioning & Market Odds](#5-hard-positioning--market-odds)
6. [Valuation, Earnings, EPS Revisions & Reverse-DCF Expectations](#6-valuation-earnings-eps-revisions--reverse-dcf-expectations)
7. [Accounting Forensics & Capital Allocation](#7-accounting-forensics--capital-allocation)
8. [SEC Filing Text Forensics & Acute 90-Day Events](#8-sec-filing-text-forensics--acute-90-day-events)
9. [Snapshot Diff Materiality Triggers (`SnapshotDiff`)](#9-snapshot-diff-materiality-triggers-snapshotdiff)
10. [Non-Existent / Intentionally Omitted Metrics](#10-non-existent--intentionally-omitted-metrics)

---

## 1. Shared Primitives, Constants & Issuer Archetypes

### Issuer Archetypes (`src/stats/issuers.rs`, `src/service/dossier.rs`)

- **`IssuerClass`** (`src/stats/issuers.rs:12-42`):
  - `BankOrInsurer` (`"bank_or_insurer"`): SEC SIC in `6000..=6499 | 6712 | 6722 | 6726 | 6770`.
  - `Reit` (`"reit"`): SEC SIC `6798`.
  - `GeneralCorporate` (`"general_corporate"`): default for all other/missing/unparseable SICs.
  - Note: In `src/stats/valuation.rs`, `GeneralCorporate` also treats Finnhub industry strings containing `"bank"` or `"insurance"` as bank/insurer, and `"reit"` as REIT.
- **Archetype tags** (`src/service/dossier.rs:149-177`, `src/stats/issuers.rs:67-83`):
  - `"retailer_leases"`: `operating_lease_liability_usd > 0.0` AND (`operating_lease_liability_usd / total_debt >= 0.25` OR `operating_lease_liability_usd / total_assets >= 0.10`).
  - `"saas_high_sbc"`: `sbc_pct_revenue >= 15.0` OR `sbc_pct_ocf >= 50.0`.

### Core Math Primitives (`src/stats/math.rs`, `src/stats/classifications.rs`, `src/stats/forensics/helpers.rs`)

- **`empirical_percentile(samples, target)`** (`src/stats/math.rs:30-54`):
  - Mid-rank formula: `((less + 0.5 * equal) / n) * 100.0`, equality tolerance `max(1e-12, 1e-12 * max(|target|, |v|))`, clamped to `0.0..=100.0`, rounded to 2 decimal places (`round2`).
- **`log_mad_z(samples, target)`** & **`log_mad_z_with_fallback(samples, target)`** (`src/stats/math.rs:189-237`):
  - Rejects non-finite values or `x <= -1.0`. Transforms `y = ln(1 + x)`, computes `med = median(y)` and `mad = median(|y - med|)`.
  - `log_mad_z`: returns `None` if `mad <= 0.0`, else `0.6745 * (ln(1 + target) - med) / mad`.
  - `log_mad_z_with_fallback`: if `mad <= 0.0`, falls back to `iglewicz_zero_mad_z`: `(ln(1 + target) - med) / max(1.2533 * mean_abs_dev, 0.25)`.
- **`rolling_dated_means(values, window, max_gap_days)`** (`src/stats/math.rs:71-114`):
  - Requires strictly increasing valid `%Y-%m-%d` dates with `0 < gap <= max_gap_days` and finite values; resets the contiguous run on gaps, duplicates, or invalid dates, emitting arithmetic means for each contiguous `window`-length run.
- **`PercentileBand`** (`classify_percentile_band`, `src/stats/classifications.rs:288-301`):
  - `<= 10.0` → `bottom_decile`
  - `<= 20.0` → `bottom_quintile`
  - `>= 90.0` → `top_decile`
  - `>= 80.0` → `top_quintile`
  - otherwise → `neutral`
- **`is_unadjusted_split_jump(prev, curr)`** (`src/stats/forensics/helpers.rs:392-394`):
  - `curr >= prev * 2.0 || curr <= prev / 2.0`.
- **Quarterly / FY Pairing Helpers**:
  - `quarterly_rows` (`src/stats/forensics/helpers.rs:262-294`): last 4 non-`FY` rows sorted ascending; requires `n >= 4`, not shadowed by a strictly newer `FY` (`latest_fy_end > tail[3].period_end`), pairwise adjacent gaps in `60..=125` days, and `tail[3] - tail[0]` span in `240..=305` days.
  - `consecutive_fy_pair` (`src/stats/forensics/helpers.rs:296-306`): latest 2 `FY` rows with a `330..=400` day gap.
  - `find_prior_year_period` (`src/stats/fundamentals.rs:519-529`): same `fiscal_period` with a `330..=400` day gap.

### Global Sample, Threshold & Freshness Constants

| Constant | Value | Where Defined |
| --- | --- | --- |
| `WIKI_MIN_SAMPLE_DAYS` | `30` days | `src/stats/mod.rs:121` |
| `FINRA_MIN_SAMPLE_DAYS` | `20` days | `src/stats/mod.rs:122` |
| `ANALYST_MIN_COUNT` | `5` analysts | `src/stats/mod.rs:124` |
| `PREDICTION_MIN_LIQUIDITY_USD` | `$10,000.0` | `src/stats/mod.rs:125` |
| `PREDICTION_MAX_SPREAD_PP` | `10.0` pp | `src/stats/mod.rs:126` |
| `NEWS_VELOCITY_MIN_SAMPLE_DAYS` | `30` days | `src/stats/mod.rs:127` |
| `NEWS_SPIKE_STANDALONE_PCTL` | `95.0` pctl | `src/stats/mod.rs:130` |
| `NEWS_CORROBORATION_PCTL` | `85.0` pctl | `src/stats/mod.rs:133` |
| `NEWS_HARD_CATALYST_MIN_SHARE_PCT` | `40.0` % | `src/stats/mod.rs:136` |
| `RETAIL_CHATTER_MIN_SAMPLE_DAYS` | `30` days | `src/stats/mod.rs:137` |
| `EPS_REVISION_MIN_SPAN_DAYS` | `23` days | `src/stats/mod.rs:138` |
| `VALUATION_MIN_HISTORY_POINTS` | `4` points | `src/stats/mod.rs:139` |
| `ANALYST_CROWDED_BUY_PCT` | `85.0` % | `src/stats/flags.rs:244` |
| `ANALYST_CROWDED_SELL_HOLD_PCT` | `25.0` % | `src/stats/flags.rs:245` |
| `CROWD_TELEMETRY_MAX_AGE_DAYS` | `7` days | `src/stats/flags.rs:251` |
| `MAX_FUTURE_SKEW_DAYS` | `1` day | `src/stats/flags.rs:266` |

- **Freshness gates** (`src/stats/flags.rs:268-285`):
  - `is_date_within_age(date_str, as_of, max_age_days)`: if `as_of` is supplied, parses `%Y-%m-%d` and checks `(as_of - obs).num_days()` is within `-1..=max_age_days` (rejecting future dates >1 day ahead and dates older than `max_age_days`).
  - `is_optional_date_fresh(date, as_of, max_age_days)`: **fail-closed** when `as_of` is `Some(_)` — missing dates return `false`.

---

## 2. All 44 Stock Empirical Flags (`EmpiricalFlag`)

Evaluated in `evaluate_empirical_flags_with_regime` (`src/stats/flags.rs`). All 44 enum variants in `EmpiricalFlag` are stock/ticker flags.

### Crowd Attention

| Flag (`snake_case`) | Exact Firing Condition | Guards & Mutual Exclusivity | Source |
| --- | --- | --- | --- |
| `wiki_attention_spike` | `wiki.status == Ok && !is_wiki_suppressed(wiki) && (percentile_90d >= 90.0 \|\| ratio_7d_to_90d_median >= 1.75)` | Suppressed for `ObituaryOrBiography` or `UnconfirmedCulturalOrBrand` context; requires `sample_days >= 30`, contiguous latest 7d window, and `rolling_7d.len() >= 10` | `src/stats/flags.rs:300-303, 603-609` |
| `news_volume_spike` | `news_velocity.status == Ok && unique_clusters_3d >= 4 && distinct_publishers_3d >= 2 && percentile_90d >= 95.0 && (log_mad_z >= 2.5 \|\| poisson_tail_p <= 0.005)` | Requires `sample_days >= 30`, `baseline_3d.len() >= 9`, and `!truncated_baseline` | `src/stats/flags.rs:673-686` |
| `news_narrative_spike_no_catalyst` | `news_volume_spike` fires AND `catalyst_share_pct` is finite `< 40.0` | Mutually exclusive with `news_volume_spike_catalyst_unavailable`; neither emits if `catalyst_share_pct >= 40.0` | `src/stats/flags.rs:687-691` |
| `news_volume_spike_catalyst_unavailable` | `news_volume_spike` fires AND `catalyst_share_pct` is `None` or non-finite | Emits explicit unavailable caveat instead of assuming confirmed catalyst or narrative-only | `src/stats/flags.rs:692-694` |
| `retail_chatter_spike` | `retail_chatter.status == Ok && ((percentile_90d >= 90.0 && mentions_24h >= 5) \|\| (rank <= 25 && mentions_24h >= max(mentions_24h_ago, 10) * 2))` | Percentile branch requires `sample_days >= 30`; rank-surge branch can fire even when `percentile_90d` is `None` | `src/stats/flags.rs:699-713` |

### Hard Positioning & Market Odds

| Flag (`snake_case`) | Exact Firing Condition | Guards & Mutual Exclusivity | Source |
| --- | --- | --- | --- |
| `finra_short_top_decile` | `finra.status == Ok && percentile_90d >= 90.0` | Mutually exclusive with `finra_short_bottom_decile`; `Ok` requires `sample_days >= 20`, contiguous 10d window (`gap <= 7d`), `rolling_10d.len() >= 10` | `src/stats/flags.rs:611-616` |
| `finra_short_bottom_decile` | `finra.status == Ok && percentile_90d <= 10.0` | Mutually exclusive with `finra_short_top_decile` | `src/stats/flags.rs:617-619` |
| `insider_cluster_buying` | `insiders.status == Ok && discretionary_buys.distinct_insiders >= 2` | 90d window, corporate insiders (`officer`/`director`/`C-suite`), open-market `P` & `!is_10b5_1` | `src/stats/flags.rs:622-627` |
| `insider_exercise_financed_selling` | `insiders.status == Ok && exercise_financed_sells_90d_usd > 0.0 && other_sells.total_usd > 0.0 && other_sells.tx_count >= 2 && (financed / other_sells.total_usd) >= 0.5` | Sell within `0..=30d` of same insider's `M`/`C`/`A`; suppresses `insider_heavy_selling` | `src/stats/flags.rs:361-370, 629-632` |
| `insider_heavy_selling` | `insiders.status == Ok && other_sells.tx_count >= 3 && discretionary_buys.tx_count == 0 && !stale_window && !exercise_financed` | `stale_window`: `(as_of - net_30d_window_end).num_days() > 14` (only when both parse); mutually exclusive with `insider_exercise_financed_selling` | `src/stats/flags.rs:635-651` |
| `odds_sharp_move` | `prediction_markets.status == Ok && max_abs_delta_7d_pp >= 10.0` | Only counts contracts where `link_basis != narrative_only`, `effective_liquidity_usd >= $10,000`, `spread_pp in 0..=10pp`, and latest quote age `<= 72h` | `src/stats/flags.rs:654-660` |

### Valuation & Consensus

| Flag (`snake_case`) | Exact Firing Condition | Guards & Mutual Exclusivity | Source |
| --- | --- | --- | --- |
| `analyst_crowded_buy` | `analyst_ratings.status == Ok && buy_pct >= 85.0` | Mutually exclusive with `analyst_crowded_sell_or_hold`; `Ok` requires `total_analysts >= 5` | `src/stats/flags.rs:662-667` |
| `analyst_crowded_sell_or_hold` | `analyst_ratings.status == Ok && buy_pct <= 25.0` | Mutually exclusive with `analyst_crowded_buy` | `src/stats/flags.rs:668-670` |
| `valuation_pe_bottom_quintile_5y` | `val.status in {Ok, Thin} && pe_ttm_5y_pctl <= 20.0` | Requires `>= 4` valid `(0, 200]` points and `< 25%` dropped | `src/stats/flags.rs:718-744` |
| `valuation_pe_top_quintile_5y` | `val.status in {Ok, Thin} && pe_ttm_5y_pctl >= 80.0` | Same | `src/stats/flags.rs:745-748` |
| `valuation_pb_bottom_quintile_5y` | `val.status in {Ok, Thin} && pb_5y_pctl <= 20.0` | Same | `src/stats/flags.rs:729-744` |
| `valuation_pb_top_quintile_5y` | `val.status in {Ok, Thin} && pb_5y_pctl >= 80.0` | Same | `src/stats/flags.rs:745-748` |
| `valuation_ev_ebitda_bottom_quintile_5y` | `val.status in {Ok, Thin} && ev_ebitda_5y_pctl <= 20.0` | Excluded for `BankOrInsurer` and `Reit` | `src/stats/flags.rs:734-744` |
| `valuation_ev_ebitda_top_quintile_5y` | `val.status in {Ok, Thin} && ev_ebitda_5y_pctl >= 80.0` | Excluded for `BankOrInsurer` and `Reit` | `src/stats/flags.rs:745-748` |
| `valuation_dislocation_positive_revisions` | `cheap_multiple` (any 5y pctl `<= 20.0`) `&& eps_revisions.status == Ok && rev_30d_pct >= 2.0` | Mutually exclusive with `valuation_cheap_falling_estimates` | `src/stats/flags.rs:752-758` |
| `valuation_cheap_falling_estimates` | `cheap_multiple && eps_revisions.status == Ok && !rising && (rev_30d_pct <= -3.0 \|\| rev_90d_pct <= -5.0)` | Maps to `ForensicTrigger::NegativeEpsRevisions` | `src/stats/flags.rs` |
| `valuation_rich_falling_estimates` | `rich_multiple` (any 5y pctl `>= 80.0`) `&& eps_revisions.status == Ok && falling` | Can co-fire with cheap flag if one multiple `<= 20` and another `>= 80` | `src/stats/flags.rs:762-764` |

### Accounting Forensics & Capital Allocation

| Flag (`snake_case`) | Exact Firing Condition | Archetype Exclusion / Gate Tier | Source |
| --- | --- | --- | --- |
| `sloan_accruals_high` | `forensics.sloan_accruals` Computed `&& ratio >= 0.10` (`>= 10%` of avg assets) | Excluded: `BankOrInsurer`, `Reit`. **Hard forensic gate**; mutually exclusive with `sloan_accruals_elevated` | `src/stats/regime.rs` |
| `sloan_accruals_elevated` | `forensics.sloan_accruals` Computed `&& 0.05 <= ratio < 0.10` | Excluded: `BankOrInsurer`, `Reit`. **Soft forensic trigger** | `src/stats/regime.rs` |
| `beneish_m_manipulation_window` | `forensics.beneish` Computed `&& m_score > -1.49` | Excluded: `BankOrInsurer`, `Reit`, interim-only. **Hard forensic gate**; mutually exclusive with `beneish_m_grey_zone` | `src/stats/regime.rs` |
| `beneish_m_grey_zone` | `forensics.beneish` Computed `&& -1.78 < m_score <= -1.49` | Excluded: `BankOrInsurer`, `Reit`, interim-only. **Soft forensic trigger** | `src/stats/regime.rs` |
| `piotroski_weak` | `forensics.piotroski` Computed `&& score <= 3 && (avail == 9 \|\| score + (9 - avail) <= 3)` | Excluded: `BankOrInsurer`, `Reit`. **Hard forensic gate** | `src/stats/regime.rs` |
| `high_sbc_burn` | `forensics.sbc_fcf` Computed `&& (sbc_pct_ocf >= 50.0 \|\| sbc_pct_revenue >= 15.0 \|\| (ocf <= 0 && sbc > 0 && sbc >= 0.5 * \|ocf\|))` | Excluded: `BankOrInsurer`, `Reit`. **Hard forensic gate** | `src/stats/regime.rs` |
| `chronic_dilution` | `forensics.dilution` Computed `&& headline_cagr_pct >= 5.0%` | All issuers included. **Hard forensic gate** | `src/stats/regime.rs` |
| `ar_outpacing_revenue` | `forensics.working_capital_divergence` Computed `&& ar_stretch_pct >= 15.0 && delta_dso_days >= 5.0` | Excluded: `BankOrInsurer`, `Reit`. **Hard forensic gate** | `src/stats/regime.rs` |
| `inventory_outpacing_revenue` | `forensics.working_capital_divergence` Computed `&& inventory_stretch_vs_revenue_pct >= 15.0 && delta_dio_days >= 5.0` | Excluded: `BankOrInsurer`, `Reit`. **Hard forensic gate** | `src/stats/regime.rs` |
| `compounding_moat` | `forensics.roic` Computed `&& roic_5y_median_pct >= 15.0` | Excluded: `BankOrInsurer`, `Reit` | `src/stats/flags.rs` |
| `refinancing_cliff` | `forensics.refinancing_cliff` Computed `&& refinancing_cliff == true` (`pro_forma_cov < 1.75 \|\| incremental_interest_pct_fcf > 25.0`, see §7) | Excluded: `BankOrInsurer` only (`Reit` included). **Hard forensic gate** | `src/stats/regime.rs` |
| `buyback_mirage` | `capital.shareholder_yield` Computed `&& gross_buybacks > 0 && (diluted_shares_yoy_delta_pct >= 0.0 \|\| sbc_ttm >= 0.75 * gross_buybacks)` | Excluded: `BankOrInsurer` only (`Reit` included). **Hard forensic gate** | `src/stats/regime.rs` |
| `uncovered_payout` | `capital.shareholder_yield` Computed `&& cash_dividends > 0 && (coverage_cashflow <= 0 \|\| cash_dividends > coverage_cashflow)` | Coverage = `reit_ffo_proxy` for REITs, `sbc_adjusted_fcf` for corporates. **Hard forensic gate** | `src/stats/regime.rs` |

### Acute 90-Day SEC Events & Regimes

| Flag (`snake_case`) | Exact Firing Condition | Guards & Mutual Exclusivity | Source |
| --- | --- | --- | --- |
| `sec_acute_distress_shock` | Any event within `[-1d, +90d]` of `as_of` matching `is_distress_shock()` (8-K `4.01`, `4.02`, `2.04`, or `NtFilingState::DelinquentActive` for `NT 10-K`, `NT 10-Q`) | Hard `ForensicTrigger` (`acute_accounting_or_distress_shock`); clears once periodic filing lands without restatement | `src/stats/regime.rs` |
| `unresolved_icfr_or_enforcement_shock` | Material filing diff discloses ICFR/enforcement/restatement keywords (`material weakness`, `subpoena`, `restatement`, `non-reliance`, `wells notice`, `sec investigation`, `doj investigation`; excluding DEF 14A clawback boilerplate) | Persists independently of `NT 10-Q`/`NT 10-K` cure via `filing_diff_distress_keywords` | `src/stats/flags.rs` |
| `sec_debt_obligation_event` | Any 8-K Item `2.03` (`item_2_03_direct_financial_obligation`) within `[-1d, +90d]` of `as_of` | Informational unless `<= 45d` and XBRL `gross_debt / EV >= 15%` or parsed Item 2.03 principal / (`live_market_cap` or `total_assets`) `>= 10%` (`material_sec_debt_shock`; fails closed when unavailable) | `src/stats/regime.rs` |
| `form_144_supply_cluster` | Count `>= 2` `Form144PlannedSale` filings within `[-1d, +90d]` of `as_of` | Feeds `discretionary_insider_selling_or_144_supply` in contrarian regime | `src/stats/regime.rs` |
| `contrarian_neglect` | `classify_contrarian_regime` returns `ContrarianRegime::ContrarianNeglect` | Mutually exclusive with all disconfirmed regimes | `src/stats/regime.rs` |
| `crowded_contested_compounder` | `classify_contrarian_regime` returns `ContrarianRegime::CrowdedContestedCompounder` | `Cheap` + `Elevated` crowd + disconfirmed + `CompoundingMoat` (`roic_5y_median >= 15%`) + `adj_fcf_ttm > 0` | `src/stats/regime.rs` |
| `contested_compounder` | `classify_contrarian_regime` returns `ContrarianRegime::ContestedCompounder` | `Cheap` + non-elevated/unconfirmed crowd + disconfirmed + `CompoundingMoat` (`roic_5y_median >= 15%`) + `adj_fcf_ttm > 0` | `src/stats/regime.rs` |
| `crowded_value_trap` | `classify_contrarian_regime` returns `ContrarianRegime::CrowdedValueTrap` | `Cheap` + `Elevated` crowd + disconfirmed (when compounder criteria not met) | `src/stats/regime.rs` |
| `value_trap` | `classify_contrarian_regime` returns `ContrarianRegime::ValueTrap` | `Cheap` + non-elevated/unconfirmed crowd + disconfirmed (when compounder criteria not met) | `src/stats/regime.rs` |
| `crowded_rich_divergence` | `classify_contrarian_regime` returns `ContrarianRegime::CrowdedRichDivergence` | `Rich` + `Elevated` crowd + forensic gate active | `src/stats/regime.rs` |
| `rich_multiple_divergence` | `classify_contrarian_regime` returns `ContrarianRegime::RichMultipleDivergence` | `Rich` + non-elevated/unconfirmed crowd + forensic gate active | `src/stats/regime.rs` |
| `fundamental_deterioration` | `classify_contrarian_regime` returns `ContrarianRegime::FundamentalDeterioration` | `Neutral` or `Unobservable` valuation + forensic gate active | `src/stats/regime.rs` |

---

## 3. Top-Level Regimes, Forensic Gates, Triage & Completeness

### Orthogonal Contrarian Regime Classifier (`classify_regime`, `src/stats/regime.rs`)

Decomposes classification into four orthogonal, strongly typed inputs configured via `RegimeThresholds::DEFAULT`:

1. **`ValuationState`** (`Cheap | Neutral | Rich | Unobservable`):
   - Evaluates `ev_ebitda`, `pb`, `forward_pe`, `pe_ttm`, `pe_suppression_reason` (`OutlierGt200`), `fcf_yield_pct`, and positive-multiple 5y percentiles (`pe_ttm_5y_pctl`, `pb_5y_pctl`, `ev_ebitda_5y_pctl`).
   - Symmetry & DuPont guards: `flow_multiples_compressed` subordinates DuPont high-ROIC `pb >= 8.0`; de-rated bubbles (`pctl <= 25.0` without an absolute floor or vetoed by `ev_ebitda >= 18.0`/`fwd_pe >= 25.0`/`pb >= 4.0`) remain `Neutral`; `cyclical_trough_floor` (`pb <= 1.2` without `fwd_pe > 20.0`, or `fcf_yield >= 7.0%` + positive SBC-adj FCF) shields cyclicals from `ev_ebitda >= 25.0`. `has_cheap_valuation_anchor` vetoes `pe_ttm <= 12.0` when `fwd_pe >= 35.0` or `ev_ebitda >= 25.0`.
2. **`CrowdState`** (`Elevated | Baseline | Cooling | Unconfirmed`):
   - Baseline-relative (`wiki_90d_pctl >= 80.0` or `ratio_7d_to_90d_median >= 1.75`, `retail_chatter.percentile_90d >= 75.0 && mentions_24h >= 5`, or `news_vel_90d_pctl >= 90.0 && unique_clusters_3d >= 4`); raw `rank` never fires `Elevated`, `mentions_24h_ratio` never vetoes 90d percentile spikes.
   - Emits `Unconfirmed` on `crowd_telemetry_degraded` or zero 90d baselines; `Cooling` when `retail_chatter.percentile_90d` is `None` (`mentions_24h_ratio < 0.75` and `wikipedia.percentile_90d <= 50.0`) or all 90d baselines sit `<= 40.0`.
3. **`ForensicGateAssessment` (`ForensicTrigger`)**:
   - Valuation-agnostic gate (`forensic_gate_active`) covering accounting, SBC/FCF (`sbc_turns_positive_fcf_negative`), `refinancing_stressed`, `negative_eps_revisions`, SEC filings, and positioning.
   - `SloanAccrualsHigh` (`>= +10%`) / `SloanAccrualsElevated` (`>= +5%`) fire on positive accruals only. Clean hypergrowth suppresses `beneish_m_manipulation_window`/`beneish_m_grey_zone` via `m_score_ex_hypergrowth` (`suppressed_metrics`).
   - Splits `AcuteAccountingOrDistressShock` (`4.01`/`4.02`/`2.04`, `NtFilingState::DelinquentActive` in 90d; timely/late cures without restatement emit `nt_late_filing_cured`) from `MaterialDebtShock` (`2.03` `<= 45d`, XBRL `gross_debt / EV >= 15%` or parsed principal / (`live_market_cap` or `total_assets`) `>= 10%`; fails closed when unavailable), and Tier-1/realized `SevereFilingDistressKeywords` (`filing_diff_distress_keywords` / `unresolved_icfr_or_enforcement_shock`) from modal Tier-2 terms (`filing_high_risk_churn`).
4. **`ConfidenceCap` (`High | Moderate | Low`)**:
   - Feeds into `classify_regime` so `ConfidenceCap::Low` degrades `CrowdedContestedCompounder` -> `ContestedCompounder`, `CrowdedValueTrap` -> `ValueTrap`, `CrowdedRichDivergence` -> `RichMultipleDivergence`, suppresses `ContrarianNeglect`, and surfaces `confidence_capped = true`.

### Triage Buckets (`TriageBucket`, `src/service/dossier.rs`)

- Variants: `action_review_required` and `quiet_thesis_intact`.
- Shared predicate `triage_bucket_for`: `action_review_required` iff `!empirical_flags.is_empty() || forensic_summary.forensic_gate_active || filing_text_diffs.iter().any(|d| d.is_material && (d.has_risk_keywords || d.is_high_churn || d.modal_hardening_count > 0 || d.extraction_confidence == "truncated_head"))`.

### Confidence Cap & Dossier Completeness (`compute_dossier_completeness`, `src/service/dossier.rs:395-684`)

Evaluates 14 dimensions (`quote`, `valuation`, `analyst_ratings`, `eps_revisions`, `earnings`, `sec_fundamentals`, `recent_filings`, `wikipedia`, `news_velocity`, `retail_chatter`, `narrative`, `insiders`, `short_volume`, `prediction_markets`):

- **`confidence_cap = "low"`**: ANY of (1) `valuation.status in {Missing, Suspect}`, (2) `sec_fundamentals.status == Missing`, (3) `insiders.status == Missing && short_volume.status == Missing`, (4) `total_faults >= 3` (`errors + extra_degraded`).
- **`confidence_cap = "moderate"`**: not `"low"` AND ANY of (1) any of the 7 core dimensions (`valuation`, `quote`, `analyst_ratings`, `insiders`, `short_volume`, `news_velocity`, `wikipedia`) has `status != Ok`, (2) `!errors.is_empty()`, (3) `!extra_degraded.is_empty()`, (4) `!finnhub_configured`.
- **`confidence_cap = "high"`**: otherwise.
- **`identity_unresolved`**: `wiki.status == Suspect && sec_fundamentals.status == Missing`.
- **`DataReadiness`**: `Ready` iff `missing_count == 0 && thin_count == 0 && suspect_count == 0 && errors.is_empty() && degraded_sources.is_empty()`; else `Partial`.

### Equity Divergence Context Partitioning (`compute_equity_divergence_context`, `src/service/dossier.rs:344-393`)

Partitions `empirical_flags` into 5 named vectors:
1. `crowd_attention_flags`: `wiki_attention_spike`, `news_volume_spike`, `news_narrative_spike_no_catalyst`, `news_volume_spike_catalyst_unavailable`, `retail_chatter_spike`.
2. `positioning_flags`: `finra_short_top_decile`, `finra_short_bottom_decile`, `insider_cluster_buying`, `insider_heavy_selling`, `insider_exercise_financed_selling`, `form_144_supply_cluster`, `odds_sharp_move`.
3. `valuation_consensus_flags`: `analyst_crowded_buy`, `analyst_crowded_sell_or_hold`, all 6 `valuation_*_quintile_5y` flags, `valuation_dislocation_positive_revisions`, `valuation_cheap_falling_estimates`, `valuation_rich_falling_estimates`, `contrarian_neglect`.
4. `forensic_trap_flags`: `sloan_accruals_high`, `sloan_accruals_elevated`, `beneish_m_manipulation_window`, `beneish_m_grey_zone`, `piotroski_weak`, `high_sbc_burn`, `chronic_dilution`, `ar_outpacing_revenue`, `inventory_outpacing_revenue`, `sec_acute_distress_shock`, `unresolved_icfr_or_enforcement_shock`, `sec_debt_obligation_event`, `crowded_contested_compounder`, `contested_compounder`, `crowded_value_trap`, `value_trap`, `crowded_rich_divergence`, `rich_multiple_divergence`, `fundamental_deterioration`, `buyback_mirage`, `uncovered_payout`, `refinancing_cliff`.
5. `quality_moat_flags`: `compounding_moat`.

---

## 4. Crowd Attention Signals

### Wikipedia Pageviews (`src/stats/attention.rs`)

- **Slug hygiene (`verify_wiki_slug`, `:92-177`)**: marks `slug_verified = false` (`Suspect`) if missing/empty, contains `%`, equals generic terms (`stock_market`, `exchange-traded_fund`, `public_company`, `corporation`, `stock`), triggers near-zero redirect guard (`median_90d_views < 5.0 && avg_7d_views < 10.0`), has legal clutter (`_pbc`, `_llc`, `_lp`, `_nv`, `_plc`, or `,`) with `median_90d_views < 50.0`, or fails normalized token overlap with `"{symbol} {name}"`.
- **Metrics (`compute_wiki_stats`, `:218-331`)**:
  - `rolling_7d = rolling_dated_means(&series, 7, 1)` (strictly consecutive calendar days).
  - `avg_7d_views_per_day`: latest 7-day contiguous mean (falls back to mean if `< 7` points, which marks status `Thin`).
  - `median_90d_views_per_day`: median of `rolling_7d` when `rolling_7d.len() >= 10` (matching `percentile_90d` and `log_mad_z`; daily fallback when `< 10`).
  - Guards for `Ok`: `slug_verified`, `sample_days >= 30`, contiguous latest 7d window, and `rolling_7d.len() >= 10`.
  - Computed when `Ok`: `ratio_7d_to_90d_median = round2(avg_7d / median_90d)` (`median_90d > 0`), `percentile_90d = empirical_percentile(&rolling_7d, avg_7d)`, `log_mad_z = log_mad_z(&rolling_7d, avg_7d)`, `percentile_band`.
- **5-Slot Financial Co-Movement Gate (`detect_financial_co_movement`, `:339-418`)**:
  - Anchor = `wiki.as_of` (`±3` calendar days unless noted). Returns `true` if ANY slot fires:
    1. **FINRA trading volume surge**: latest positive `finra_total_vol` within `±3d` is `>= 1.5 * median(all positive finra_total_vol)`.
    2. **Price move**: `|quote.change_pct| >= 3.0%` within `±3d`.
    3. **Catalyst-driven news velocity**: `news_velocity.percentile_90d >= 85.0` (`NEWS_CORROBORATION_PCTL`), `dominant_event_type != "executive_obituary_cultural"`, finite `catalyst_share_pct >= 40.0` (`NEWS_HARD_CATALYST_MIN_SHARE_PCT`), within `±3d`.
    4. **Material 8-K**: any `"8-K..."` filing date within `±3d`.
    5. **Imminent earnings**: `upcoming_earnings_date` in `0..=7` days ahead of anchor.
- **Spike classification (`apply_wiki_spike_filter`, `:422-486`)**: suppresses `wiki_attention_spike` when audit marks non-company page (`Suspect`), obituary/biography without co-movement, cultural edits without financial edits or co-movement, or no financial co-movement/edits.

### ApeWisdom Retail Chatter (`src/stats/retail_chatter.rs:77-243`)

- Unions `global_sync_dates` and ticker rows across a trailing 90-calendar-day window (`latest_date - 89d ..= latest_date`), zero-filling absent dates (`mentions_24h = 0`) when the global sync succeeded.
- `mentions_24h_ratio = round2(mentions_24h / mentions_24h_ago)` (`mentions_24h_ago > 0`).
- **Guards**: requires `sample_days >= 30` and at least one day with `mentions > 0` to populate `percentile_90d`, `mentions_log_mad_z` (via `log_mad_z_with_fallback`), and `percentile_band`. Emits `MetricStatus::Thin` when `sample_days < 30` and `percentile_90d` is `None`.

### Deduplicated News Velocity & Catalyst Classifier (`src/stats/news_velocity.rs`)

- **Clustering (`:186-316`)**: deduplicates headlines within `[now - 90d, now + 24h]` into `StoryCluster`s (`<= 48h` from cluster's `latest_article_at`, `<= 7d` from first article) using canonical URL match or headline overlap (`jaccard >= 0.60`, `min_tokens = 3`, `containment >= 0.78`).
- **3-Calendar-Day Non-Overlapping Blocks (`:342-407`)**:
  - Current 72h count: `unique_clusters_3d`, `raw_articles_3d`, `syndication_ratio_3d = round2(raw / max(unique, 1))`, `distinct_publishers_3d`.
  - Baseline: non-overlapping prior 72h blocks `1..=floor(sample_days.clamp(3, 90) / 3) - 1`. (Local RSS baselines clamp earliest timestamp to `collection_started_at`.)
- **Guards (`:439-490`)**:
  - Sample floor: `sample_days >= 30 && baseline_3d.len() >= 9` (else `Thin` `"thin_baseline"`).
  - Truncated baseline: `zero_blocks > 0 && ((zero_blocks / len >= 0.25 && nonzero_mean >= 8.0) || (median == 0.0 && nonzero_mean >= 5.0))` (else `Thin` `"truncated_baseline"`).
- **Anomaly stats (`:491-532`)**: `median_90d_3d_clusters`, `ratio_3d_to_90d_median` (`None` if median `== 0`), `percentile_90d`, `log_mad_z` (using `1.4826 * mad_y` or Iglewicz fallback), `poisson_tail_p` (`P(X >= unique_clusters_3d | lambda)` with `lambda = upper_trimmed_mean(baseline, 5%).max(0.15)`).
- **Catalyst classification (`:409-432, 559-788`)**: assigns each cluster strictly in precedence order (with `±2d` SEC 8-K item confirmation): `earnings_guidance`, `ma_corporate_action`, `regulatory_legal`, `executive_obituary_cultural`, `analyst_action`, `unclassified_narrative`.
  - `catalyst_share_pct = round2((earnings_guidance + ma_corporate_action + regulatory_legal + analyst_action) / unique_clusters_3d * 100.0)`.

---

## 5. Hard Positioning & Market Odds

### Form 4 Insiders (`src/stats/positioning.rs`, `src/db/repo/models.rs`)

- **Transaction buckets** (`Form4TxClass`, 90-day lookback):
  - `TaxWithholding` (`F` or tax flag) → `tax_withholding_noise_90d_usd` (excluded from signal buckets).
  - `DerivativeOrGrantMechanic` (`M`, `C`, `A`, `G`, `I`, etc.) → `exercise_award_noise_90d_usd` (excluded from signal buckets).
  - Corporate insider (`is_corporate_insider`) open-market `P`/`S` splits into `discretionary_buys` (`!is_10b5_1`), `plan_10b5_1_buys`, `other_sells` (`S` + `!is_10b5_1`), `plan_10b5_1_sells`.
  - Non-corporate `>=10%` owners go to `TenPctOwnerSummary`.
- **Clusters & windows**:
  - `count_14d_clusters`: greedy non-overlapping `<= 14`-day windows with `>= 2` distinct insiders (`rpt_owner_cik` else uppercased name).
  - `discretionary_cluster_buy_30d`: rolling 30-day window `[end_date - 29d, end_date]` maximizing `(distinct_insiders, role_weighted_usd, window_end)`, using role weights `CSuite = 3.0`, `Officer = 2.0`, `Director = 1.0`, `TenPctOwner | Other = 0.5`.
  - `net_30d_usd` / `discretionary_net_30d_usd`: 30 days ending on `latest_trade_date` (`+1.0x`/`-1.0x` unweighted; `+1.0` disc buy, `+0.5` plan buy, `-1.0` disc sell, `-0.25` plan sell).
  - `exercise_financed_sells_90d_usd`: sums corporate discretionary sells occurring `0..=30` days after the same insider's `M`/`C`/`A` transaction.
  - `stake_change_pct`: `+(shares / pre) * 100` (or `100.0` for new positions from `<1` share) / `-(shares / pre) * 100`.
- **`InsiderRegime`** (`:931-939`): keyed on `(discretionary_buys.distinct_insiders, other_sells.distinct_insiders)` → `(>0, 0) = net_buying`, `(0, >=2) = clustered_selling`, `(0, 0) = quiet`, else `mixed`.
- **Hygiene guards**: marks `Suspect` (`"post_ipo_window"`) if `0 < finra_sample_days < 20 && other_sells.tx_count > 0`; downgrades `Ok` to `Thin` (`"fetch_cap_truncated"`) if Form 4 fetches hit cap.

### FINRA Daily Short Volume (`compute_finra_short_stats`, `src/stats/positioning.rs:445-558`)

- Daily short ratio = `(finra_short_vol / finra_total_vol).clamp(0.0, 1.0)` (fallback `finra_short_ratio`).
- `rolling_10d = rolling_dated_means(&dated_ratios, 10, 7)` (10 trading days, max `7` calendar-day gap).
- Outputs (`round2` percentages): `avg_10d_short_pct`, `median_90d_short_pct`, `latest_short_pct`, `latest_vs_10d_avg_pp = latest_short_pct - avg_10d_short_pct`.
- `Ok` requires `sample_days >= 20`, contiguous latest 10d window, and `rolling_10d.len() >= 10`; populates `percentile_90d` and `percentile_band`. *(No 5d/30d short ratios or z-score exist.)*

### Finnhub Analyst Consensus (`compute_analyst_rating_stats`, `src/stats/fundamentals.rs:285-383`)

- `total_analysts = strong_buy + buy + hold + sell + strong_sell`. `total < 5` (`ANALYST_MIN_COUNT`) → `Thin` (`AnalystCrowding::Unrated`).
- `buy_pct = round2((strong_buy + buy) / total * 100)`, `sell_pct = round2((sell + strong_sell) / total * 100)`, `buy_pct_delta_1m_pp` vs prior row `20..=45` days earlier.
- When `Ok`: `buy_pct >= 85.0` → `crowded_buy`, `<= 25.0` → `crowded_sell_or_hold`, else `neutral`.

### Ticker-Linked Prediction Markets (`src/stats/markets.rs:109-225`, `src/service/markets.rs:767-860`)

- `LinkBasis`: `direct_settlement`, `macro_proxy`, `narrative_only`.
- `effective_liquidity_usd = max(liquidity_usd, open_interest_usd, volume_usd)` (finite `>= 0`).
- **Primary signal eligibility**: `link_basis != narrative_only` AND finite `yes_prob_pct in 0..=100` AND `effective_liquidity_usd >= $10,000` AND finite `spread_pp in 0..=10.0`.
- **Snapshot deltas**: nulled if latest snapshot is `> 72h` old (`3 * 86_400s`); otherwise matches prior snapshots around `24h` (`±12h`, `>= 12h` prior), `7d` (`±3d`), and `14d` (`±3d`). `max_abs_delta_7d_pp >= 10.0` triggers `odds_sharp_move`.

---

## 6. Valuation, Earnings, EPS Revisions & Reverse-DCF Expectations

### Valuation (`src/stats/valuation.rs`)

- **TTM XBRL aggregation (`ttm_xbrl_sum`)**: uses latest `FY` if newer than latest quarter (or same `period_end` and non-`Q4`), else sums 4 consecutive quarters (`quarterly_rows`), with `FY` fallback if `q_date - fy_date <= 400d`.
- **Currency & Share-Class Integrity**:
  - Non-USD XBRL (`currency != "USD"`) suppresses XBRL-derived EV, P/E, P/B, EV/EBITDA, XBRL FCF yield, net cash % mcap, and buyback yield (`confidence_flag = "currency_mismatch"`).
  - `share_class_or_adr_mismatch`: triggers if `|(implied_xbrl_mcap / finnhub_mcap) - 1.0| > 0.15` OR quote price is `> 3x` outside Finnhub 52w low/high.
- **Multiples & Yields (`(0.0, 200.0]` validity bounds on P/E, Forward P/E, P/B, EV/EBITDA)**:
  - `enterprise_value_usd`: `market_cap + total_debt + preferred + minority_interest - cash_st` (no debt zero-fill; excludes `BankOrInsurer` & ASC 842 operating leases, which are reported separately in `EvComponents`).
- **`pe_ttm` & `forward_pe`**: Preserve exact `Some(f64)` values for all positive-earnings issuers (including `> 200x`) in structs, JSON/DB, and yield percentiles (`<= 0` NI sets `pe_suppression_reason = NonPositiveEarnings`; `> 200x` sets `pe_ttm_display = ">200x"` / `forward_pe_display = ">200x"` and exact `earnings_yield_ttm_pct` / `forward_earnings_yield_pct`, while CLI renders `>200x ({ep:.2}% E/P)`).
  - `pb`: XBRL `market_cap / equity` fallback Finnhub P/B (`<= 0` equity suppresses; XBRL `> 200` blocks fallback).
  - `ev_ebitda`: `xbrl_ebitda = ttm_opinc + ttm_da`; XBRL `ev / ebitda` fallback Finnhub (`<= 0` EV/EBITDA suppresses; excluded for `BankOrInsurer` & `Reit`).
  - `fcf_yield_pct` **(pre-SBC)**: `(ttm_ocf - |ttm_capex|) / market_cap * 100` fallback `100.0 / finnhub_p_fcf` (excluded for `BankOrInsurer` & `Reit`).
  - `operating_margin_ttm_pct`: `ttm_opinc / ttm_rev * 100` fallback Finnhub.
  - `net_cash_pct_mcap`: `(cash_st - total_debt) / market_cap * 100` (excluded for `BankOrInsurer`).
  - `gross_buyback_yield_pct`: `sum(|buybacks_usd|) / market_cap * 100`.
  - `net_diluted_share_chg_yoy_pct`: YoY diluted shares change across `330..=400d`.
- **5-Year Medians & Percentiles**: primary `pit_sec_xbrl` basis reconstructs monthly 5y P/E, P/B, and EV/EBITDA from local split-adjusted daily closes and PIT SEC XBRL (`first_filed_date <= trade_date`, requiring `>= 12` monthly points spanning `>= 1,460d`); falls back to `finnhub` series (`(0.0, 200.0]`, `>= 4` valid points AND `< 25%` dropped) when PIT history is unavailable or share-class/currency mismatched. Corrupted `series_json` logs a warning and appends a note to `ValuationStats.reason`.

### Earnings & SEC Quarterly Actuals (`src/stats/fundamentals.rs`)

- **Earnings (`compute_earnings_stats`, `:386-517`)**: earliest `"upcoming"` entry `>= today (UTC-5)` plus up to 4 latest `"surprise"` rows (`surprise_usd = actual - estimate`, `surprise_pct` nulled if `|estimate| < 0.01`, beat/miss tolerance `±1e-6`).
- **SEC Fundamentals (`compute_sec_fundamentals_stats`, `:531-637`)**: latest single-quarter revenue, diluted EPS, `yoy_revenue_growth_pct` (`330..=400d` prior same period, `cur >= 0 && prev > 0`), and `recent_periods` table (4Q + latest FY).

### EPS Revisions (`src/stats/eps_revisions.rs:52-173`)

- Deduplicates snapshots by date for the target fiscal period; looks back `30 ± 7d` (`23..=37d`) for `rev_30d_pct` and `90 ± 7d` (`83..=97d`) for `rev_90d_pct` via `((latest - prior) / |prior|) * 100`.
- **Guards**:
  - `span_days < 23` (`EPS_REVISION_MIN_SPAN_DAYS`) → `Thin` (`"accumulating_history"`).
  - `!prior.is_finite() || |prior| < 0.10 || prior * latest < 0.0` → nulls revision % and sets `confidence_flag = "near_zero_eps_denominator"`.

### Reverse-DCF Expectations (`src/stats/expectations.rs:48-324`)

- Excluded (`NotApplicable`): `BankOrInsurer`, `Reit`.
- **2-Stage DCF (`PROJECTION_YEARS = 10`)**:
  - `PV = sum_{t=1..=10}[base_fcf * (1 + g)^t / (1 + r)^t] + TV / (1 + r)^10`.
  - `dossier.rs:95-101` supplies `market_cap_usd` as `ev_usd`, `ttm_sbc_adjusted_fcf_usd` (`OCF - |CapEx| - SBC`, fallback `OCF - |CapEx|`), and `sbc_adjusted_fcf_cagr_5y` (`3..=5y` annual FY CAGR).
- **Inversion**: bisection (`max 200 iters`, `tol = 1e-12`) over `g in [-0.95, 15.0]` (`-95%` to `+1500%` CAGR) across a **2×3 grid**: `hurdle_rate in {10%, 12%}` × `terminal in {Exit 12x, Exit 18x, Gordon 2.5%}`.
- **Headline & Stance**: Base cell = `10%` hurdle + `18x` exit. `expectations_gap_pp = round2((base_implied - historical_5y_cagr) * 100)`; `stance` is `acceleration_priced` (`> 0`), `deceleration_priced` (`< 0`), or `neutral`.

---

## 7. Accounting Forensics & Capital Allocation

### `src/stats/forensics/`

1. **`sbc_fcf`** (`accruals.rs:14-101`, excludes `BankOrInsurer` & `Reit`): 4Q TTM (fallback latest FY). `fcf_ttm_usd = ocf - |capex|`, `sbc_adjusted_fcf_ttm_usd = fcf - sbc`, `sbc_pct_ocf` (nulled on `ocf <= 0`), `sbc_pct_revenue`.
2. **`dilution`** (`accruals.rs:103-204`, **all issuers included**): contiguous trailing FY slice after last `is_unadjusted_split_jump`, requiring `>= 3` points. Computes 3y (`>=4` rows) & 5y (`>=6` rows) diluted share CAGRs, `net_share_change_5y_pct`, `net_cost_per_share_retired_usd` (if net shrink `> 0.5%`). `>= 5.0%` headline CAGR → `ChronicDilution`; `<= -1.0%` → `Shrinking`.
3. **`sloan_accruals`** (`accruals.rs:206-290`, excludes `BankOrInsurer` & `Reit`): `ratio = round4((NI_t - OCF_t) / ((TA_t + TA_{t-1}) / 2))`, preferring TTM when 4 consecutive quarters outdate the latest FY `10-K` (else consecutive FYs). Normal `< 0.05`, Elevated `0.05..0.10`, High `>= 0.10`.
4. **`beneish`** (`accruals.rs`, `mod.rs`, excludes `BankOrInsurer`, `Reit`, interim-only): requires `consecutive_fy_pair` (`330..=400d`) and `>= 4` of 8 indices, all 8 for `m_score` (plus counterfactual `m_score_ex_hypergrowth` when `SGI >= 1.50`):
   - `DSRI = (AR_t/Rev_t)/(AR_p/Rev_p)`, `GMI = ((Rev_p-COGS_p)/Rev_p)/((Rev_t-COGS_t)/Rev_t)`, `AQI = (1-(CA_t+PPE_t)/TA_t)/(1-(CA_p+PPE_p)/TA_p)`, `SGI = Rev_t/Rev_p`, `DEPI = (DA_p/(DA_p+PPE_p))/(DA_t/(DA_t+PPE_t))`, `SGAI = (SGA_t/Rev_t)/(SGA_p/Rev_p)`, `LVGI = lev_t/lev_p` (`TL/TA` fallback `Debt/TA`), `TATA = (NI_t-OCF_t)/TA_t`.
   - `M = -4.84 + 0.920*DSRI + 0.528*GMI + 0.404*AQI + 0.892*SGI + 0.115*DEPI - 0.172*SGAI + 4.679*TATA - 0.327*LVGI`.
   - Clean `<= -1.78`, Grey Zone `(-1.78, -1.49]`, Manipulation Window `> -1.49`.
5. **`piotroski`** (`balance_sheet.rs`, excludes `BankOrInsurer` & `Reit`): requires `consecutive_fy_pair` and `>= 6` of 9 criteria (`NI>0`, `OCF>0`, `dROA>0`, `OCF>NI`, `lev` non-increasing via `Debt/TA` fallback `TL/TA`, `CR` improving, `GM` improving, `ATO` improving, `shares_t <= shares_p * 1.005` split-guarded). Weak if `score <= 3 && (avail == 9 || score + (9 - avail) <= 3)`.
6. **`working_capital_divergence`** (`balance_sheet.rs`, excludes `BankOrInsurer` & `Reit`): prefers latest post-10K quarter vs matched prior-year quarter (`330..=400d`, fallback 2 FYs); computes `ar_stretch_pct`, `inventory_stretch_vs_revenue_pct`, `inventory_stretch_vs_cogs_pct`, `delta_dso_days`, `delta_dio_days`; divergent if `stretch_pct >= 15.0% && delta_days >= 5.0d` (AR/DSO or Inv/DIO).
7. **`roic`** (`balance_sheet.rs:248-371`, excludes `BankOrInsurer` & `Reit`): `NOPAT = EBIT * (1 - 0.21)` if `EBIT > 0` else `EBIT`; `IC = Debt + Equity + Pref + Minority - max(0, Cash - 0.02 * Rev)` (excludes ASC 842 operating leases); uses average IC when prior FY is `330..=400d` earlier. Requires `>= 2` annual points; computes `roic_5y_median_pct` (`>= 15.0%` = `compounding_moat`) plus 3y/5y incremental `roiic` when span matches `[k*330, k*400]d` and `dIC / IC_{t-k} >= 1%`.
8. **`refinancing_cliff`** (`refinancing.rs:19-298`, excludes `BankOrInsurer`; `Reit` included): `NotApplicable` when `total_debt <= 0`. Uses 4Q TTM (fallback FY): computes `near_term_debt = short_term_debt.clamp(0, total_debt)`, `effective_interest_rate_pct = interest / total_debt * 100`, benchmark `5Y Treasury + IG/HY OAS` (`prefer_hy` if `trailing_cov < 4.0`, fallback `4.25% + 1.75% / 4.25%`), `repriced_rate = max(effective, benchmark)`, `incremental_interest_usd`, `pro_forma_interest_coverage_x`, `incremental_interest_pct_fcf`. Fires **`refinancing_cliff`** iff `!net_cash_balance_sheet && near_term_debt > 0 && trailing_cov >= 2.5 && (pro_forma_cov < 1.75 || incremental_interest_pct_fcf > 25.0)`.
9. **`balance_sheet_delta`** (`balance_sheet.rs:373-471`, excludes `BankOrInsurer`): YoY gross debt and ASC 842 lease deltas vs prior FY or prior-year quarter, using `fiscal_period_label` (anchor-date delta for non-calendar/52-53w FYEs).

### `src/stats/capital.rs`

1. **`waterfall_ttm`** (`:223-312`, excludes `BankOrInsurer` & `Reit`): 10-line cash waterfall (`ocf`, `capex`, `free_cash_flow`, `sbc`, `dividends`, `buybacks`, `acquisitions`, `debt_repayment`, `debt_issuance`, `net_cash_change`) over 4Q TTM or latest FY.
2. **`buyback_efficiency`** (`:314-411`, excludes `BankOrInsurer` & `Reit`): split-guarded `avg_repurchase_price = buybacks / shares_retired` and `efficiency_pct = current_price / avg_repurchase_price * 100` when `buybacks > 0 && shares_retired > 0`.
3. **`shareholder_yield`** (`:463-598`, excludes `BankOrInsurer`; `Reit` included): `diluted_shares_yoy_delta_pct`, `gross_shareholder_yield_pct`, `net_shareholder_yield_pct` (`(buybacks + divs - sbc) / mcap`), `effective_shareholder_yield_pct` (`-share_delta + div_yield`), `uncovered_payout` (divs > `reit_ffo_proxy` for REITs or `sbc_adjusted_fcf` for corporates), and **`buyback_mirage`** (`gross_buybacks > 0 && (share_delta >= 0 || sbc_ttm >= 0.75 * gross_buybacks)`).
4. **`refinancing`** (`:600-698`, excludes `BankOrInsurer` & `Reit`): `debt_ebitda`, `interest_coverage`, and `RefinancingTier`: `Stressed` (`debt_ebitda > 5.0 || cov < 2.5`, or `elevated_debt && HY_OAS > 5.0`), `Elevated` (`debt_ebitda > 3.0 || cov < 4.0 || HY_OAS > 5.0`), else `Comfortable`.

---

## 8. SEC Filing Text Forensics & Acute 90-Day Events

### 10-K / 10-Q / DEF 14A Diffs (`src/stats/filing_diff.rs`)

- **Tracked sections**: 10-K (`risk_factors`, `legal_proceedings`, `mda`, `liquidity`, `debt_covenants`, `critical_accounting`), 10-Q (first 5), DEF 14A (`executive_comp`, `say_on_pay`, `golden_parachutes`, `clawback`, `related_party`). Cap `SECTION_LINE_CAP = 4_000` (`extraction_confidence = "truncated_head"` if exceeded); drops tables & boilerplate cross-references (`<= 380` chars); normalizes footnote numbers (`note <n>`).
- **Jaccard churn & high churn**: `round3(1 - |intersection| / |union|)` (`None` if `prior_missing`). `is_high_churn` fires when `is_material && item_code in {"risk_factors", "critical_accounting"} && jaccard_churn >= 0.35`.
- **Risk keywords (19 phrases)**: `classify_paragraph_risk_keywords` separates Tier-1 distress (`"going concern"`, `"material weakness"`, `"substantial doubt"`, `"restatement"`, `"non-reliance"`, `"bankruptcy"`, `"chapter 11"`, `"receivership"`, `"delisting"`, `"covenant violation"`, `"sec investigation"`, `"doj investigation"`, `"wells notice"`, `"subpoena"`) and realized Tier-2 events (`"event of default"`, `"notice of default"`, `"impairment charge"`, `"impairment loss"`, `"realized ransomware"`) from modal boilerplate (`"impairment"`, `"cybersecurity incident"`, `"data breach"`, `"ransomware"`, `"default"`).
- **Modal hardening (`detect_modal_hardening`, `:775-831`)**: checks paragraph pairs (Jaccard `>= 0.25`) shifting from hypothetical modals (`may`, `could`, `might`, `would`, `potentially`) to realized outcomes (`has`, `have`, `had`, `did`, `experienced`, `incurred`, `suffered`, `breached`, `violated`, `defaulted`, `"adversely affected"`, `"materially impacted"`, `"resulted in"`).
- **Thesis-drift priority score**: section weight (`risk_factors = 3.0`, `liquidity | debt_covenants = 2.8`, `legal_proceedings = 2.5`, `critical_accounting = 2.0`, `mda = 1.2`, others `1.0`) × `(1 + 50*modal_hardened + 30*kw_hits + 25*numeric_changed + 20*is_new_risk)` (date roll-forwards `0.05`), plus `modal_hardening_count * 10 + risk_keywords.len() * 5`.
- **Redlines & truncation**: word-level LCS pairs clipped at **320 chars** (`clean_prose_excerpt_checked`) and **80 words**/side (`redline_truncated = true` when clipped).

### 8-K Priority Items & Acute 90-Day Shocks (`src/sources/edgar/filings.rs`, `src/db/repo/models.rs`, `src/stats/forensics/mod.rs`)

- **14 Priority 8-K item codes (`is_priority_8k_item`)**: `1.01`, `1.02`, `1.03`, `1.05`, `2.01`, `2.02`, `2.03`, `2.04`, `2.05`, `2.06`, `4.01`, `4.02`, `5.02`, `8.01`. (`new_priority_8k_items` triggers on priority codes absent from all prior 8-Ks in the submissions window.)
- **5 Distress shock kinds (`SecAcuteEventKind::is_distress_shock`)**: `Item401AuditorChange` (`4.01`), `Item402NonRelianceRestatement` (`4.02`), `Item204TriggeringEventAcceleration` (`2.04`), `LateFilingNt10k` (`NT 10-K`), `LateFilingNt10q` (`NT 10-Q`). `classify_nt_filing_state` classifies `NT` notices into orthogonal `NtFilingState` (`None | DelinquentActive | CuredTimely | CuredLate`) against `5d`/`15d` Rule 12b-25 deadlines (rolled past weekends/holidays) and subsequent `10-Q`/`10-K` filings (`nt_late_filing_cured`), clearing active filing-delinquency shock once filed without restatement while leaving unresolved ICFR/enforcement disclosures on `unresolved_icfr_or_enforcement_shock` / `filing_diff_distress_keywords`. Both `compute_forensics` and `summarize_acute_events_90d` use `MAX_FUTURE_SKEW_DAYS = 1` (`[as_of - 90d, as_of + 1d]`).

---

## 9. Snapshot Diff Materiality Triggers (`SnapshotDiff`)

Evaluated in `diff_snapshots` (`src/stats/diff.rs`):

- **Fast path**: identical `fingerprint` → `DiffSeverity::Unchanged`.
- **`Actionable`** iff any of: `added_flags` non-empty, `removed_flags` non-empty, `new_primary_events` non-empty (`latest_form4_accession`, `latest_10q_accession`, or `latest_10k_accession` changed to a new `Some`), or `material_metric_moves` non-empty; else `Minor`.
- **`MetricMoveKind`**: `NewlyAvailable` (`None -> Some`) and `Unavailable` (`Some -> None`) are always material; otherwise uses `DiffThresholds::default()`:
  - **`pe_ttm`, `ev_ebitda`**: if `previous >= 0.5` (`MIN_RELATIVE_BASE`) and `current > 0.0`, triggers `Relative` when `|(curr - prev) / prev * 100| >= 5.0%`; otherwise falls back to `Absolute` (`relative_change_pct: None`) when `|curr - prev| >= 1.0`.
  - **`fcf_yield_pct`, `operating_margin_ttm_pct`, `net_cash_pct_mcap`, `yoy_revenue_growth_pct`**: `Absolute` when `|delta| >= 2.0` pp.
  - **`insider_net_30d_usd`**: `Absolute` when `|delta| >= $100,000`.
  - **`attention_z_score`, `retail_chatter_z_score`, `news_velocity_z_score`**: `Absolute` when `|delta| >= 0.75`.
  - **`prediction_probability:<venue>:<external_id>`**: `Absolute` when `|delta| >= 8.0` pp (or key entry/exit).

---

## 10. Non-Existent / Intentionally Omitted Metrics

Confirmed absent in code so prompts/memos never fabricate them:
- No `WACC` or `ROIC - WACC` spread (expectations grid uses fixed `10%` / `12%` equity hurdles; ROIC uses `>= 15%` moat threshold).
- No `cash_runway` months metric.
- No standalone `OCF / NI` or `FCF / NI` cash-conversion ratio field (modeled via Sloan accruals and Piotroski `OCF > NI`).
- No `DSO` or `DIO` day-count metrics (working capital uses AR/Inventory vs. Revenue/COGS YoY pp spreads; Beneish uses `DSRI`).
- No `short_ratio_5d`, `short_ratio_30d`, or short-volume `z_score` (FINRA uses 10-trading-day mean & 90d percentile).
- No stock news 24h/7d/30d buckets (uses non-overlapping 72h story-cluster blocks over 90d).
- No lease-adjusted EV, IC, or net cash figure (ASC 842 operating leases are kept excluded and disclosed separately).
