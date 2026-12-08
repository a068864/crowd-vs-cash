# Quantitative, Financial, Microstructure & Signal Integrity Audit

Audit of `crowd-vs-cash-fundamentals-forensics` (Rust). Every finding below was verified against the implementation (never comments or docs), with exact `file:line`, a worked counterexample, and a falsifiable test. Production code was **not** modified.

Method notes: all Pass 1–6 files were read in full (with `cli_output.rs`/`service/sync.rs` audited via targeted tracing of every metric that reaches them); baseline `cargo test` was run before any conclusions; the five XBRL sector fixtures (`tests/fixtures/xbrl/*`) were checked for tag coverage against the parser's concept lists.

## 0. Remediation Status (post-audit)

All ten P1 findings and all remediable P2 findings are FIXED and test-pinned as of the six remediation batches (commits `bb5d910` … `15b825f`). Suite grew 311 -> 346 tests, all green, clippy `-D warnings` clean.

| Finding | Status | Batch / Commit |
|---|---|---|
| F-01 EV omits preferred + minority interest | **Fixed** (migration 0010, explicit `enterprise_value` constructor) | 5 / `458da34` |
| F-02 Piotroski missing components score 0 | **Fixed** (`available_components`, gated `piotroski_weak`) | 2 / `6f7c782` |
| F-03 leverage cross-basis | **Fixed** (shared `leverage_pair`, one basis both years) | 1 / `bb5d910` |
| F-04 sbc_pct_ocf sign inversion | **Fixed** (null + `negative_ocf` basis note; explicit burn-magnitude flag branch) | 1 / `bb5d910` |
| F-05 XBRL restatement vintages | **Interim fixed** (`restated_inputs` on amendment forms; dual-vintage storage deliberately deferred — see below) | 5 / `458da34` |
| F-06 Polymarket YES-order assumption | **Fixed** (outcomes-label resolution, binary-no-Yes -> null) | 3 / `64652f8` |
| F-07 cross-venue meeting merge | **Fixed** (month + qualifier equality for fed/gdp/recession) | 3 / `64652f8` |
| F-08 FINRA silent-zero median | **Fixed** (None propagation; zero-fill annotation invariant) | 1 / `bb5d910` |
| F-09 filing-diff 400-line cap, "full" | **Fixed** (4,000-line cap, `truncated_head` label, lines_examined in provenance) | 3 / `64652f8` |
| F-10 negative-TA sign flips | **Fixed** (positive-asset guards incl. Sloan `avg_ta`) | 1 / `bb5d910` |
| F-11 ev_to_fcf_ttm naming | **Fixed** (migration 0010 rename to `equity_p_fcf_ttm`) | 5 / `458da34` |
| F-12 Piotroski hardcoded missing list | **Fixed** (runtime field-level detection) | 2 / `6f7c782` |
| F-13 TTM/FY basis drift | **Fixed** (typed `PeriodBasis` on SbcFcfProfile + waterfall) | 2 / `6f7c782` |
| F-14 dead `financial_sector_ev_excluded` doc | **Fixed** (removed; exclusion note pinned by test) | 4 / `d18cd88` |
| F-15 stale CFTC dataset IDs | **Fixed** (comments; detailed-only guard already tested) | 4 / `d18cd88` |
| F-16 REIT SIC over-capture | **Fixed** (6798-only; 6552/6510 are GeneralCorporate) | 4 / `d18cd88` |
| F-17 insider window staleness | **Fixed** (`net_30d_window_end` + >14d stale suppression via `as_of`) | 3 / `64652f8` |
| F-18 Form 4 dedup without owner | **Fixed** (rpt_owner_cik in the dedup key) | 3 / `64652f8` |
| F-19 one_day_price_change unvalidated | **Fixed** (finite, [-1,1] range) | 3 / `64652f8` |
| F-20 Kalshi cents contract | **Pinned** (edge-case test incl. the 1-cent case + shortcut note) | 3 / `64652f8` |
| F-21 log_mad_z NaN leak | **Fixed** (rejects ln(1+x)-undefined inputs) | 1 / `bb5d910` |
| F-22 flag doc undercount | **Fixed** (all 31 flags documented; both-direction parity test) | 4 / `d18cd88` |
| F-23 FOMC schedule expiry | **Guarded** (freshness test fails when current-year coverage thins) | 4 / `d18cd88` |

**F-05 resolution (decision taken):** full dual-vintage (`as_reported` vs `latest`) persistence was assessed as not clean within one migration — it needs a new facts table plus a parallel forensic read path. The user chose to **keep the interim `restated_inputs` amendment flag as the final resolution**: as-reported vintages are disclosed, not preserved (a 10-K/A overwrites the original 10-K values in the DB), and the vintage rule (newest filed wins) is test-pinned.

**Frozen trade-offs:** all 18 methodological assumptions in Section 3 were left untouched except where a finding required a change (Piotroski completeness semantics per the decision locks).

## 1. Executive Ledger

| Pass | P0 | P1 | P2 | Trade-off/Assumption | Notes |
|---|---|---|---|---|---|
| 1. Statistical primitives | 0 | 0 | 1 | 2 | `math.rs` is small and guarded |
| 2. Fundamentals/XBRL/forensics/valuation/capital | 0 | 6 | 5 | 8 | Richest pass; Beneish/Sloan formulas exact |
| 3. Macro/rates | 0 | 0 | 0 | 3 | Units verified (WALCL/RRP/TGA scaling correct) |
| 4. Microstructure/positioning/insiders | 0 | 3 | 6 | 4 | Kalshi/FINRA/Form4 parsers strong |
| 5. Expectations/attention/flags | 0 | 1 | 1 | 4 | Poisson/z math exact; doc parity near-exact |
| 6. Pipeline/cross-layer/tests | 0 | 0 | 0 | 1 | Units flow end-to-end cleanly; golden tests real |
| **Total** | **0** | **10** | **13** | **22** | |

**Baseline `cargo test`: 311 tests, 0 failed, exit 0** (lib 159 + integration 152).

**Headline result:** zero P0 corruption-class defects were found. The codebase's `Option`/`MetricValue` discipline (missing facts never coerce to `0.0`; sector gating via `IssuerClass`), COALESCE-preserving upserts, and single-point unit conversions (probabilities 0–1 → pp exactly once at `service/markets.rs:652/726`) eliminate the classic silent-wrong-number classes. What remains are P1 domain/edge-case breakdowns and P2 label/doc drift — each with a concrete counterexample below.

---

## 2. Detailed Findings (P0 → P1 → P2)

### F-01 [P1] Enterprise Value omits Preferred Stock and Minority Interest
- **Location:** `src/stats/valuation.rs:360-366` (EV = `market_cap + total_debt − cash_st`); secondary: `src/stats/capital.rs` (refinancing leverage uses same debt basis — unaffected structurally).
- **Code vs. Standard:** Canonical EV = MarketCap + Total Debt + **Preferred + Minority Interest** − Cash & Equivalents. The implementation's own docstring documents the simplified formula, but EV/EBITDA at `valuation.rs:435` divides consolidated-scope EBITDA (includes 100% of subsidiaries) by an equity-only-plus-debt EV.
- **Worked counterexample:** Consolidated company: MC = $100M, debt = 0, cash = 0, noncontrolling interest = $50M, consolidated EBITDA = $15M. Code: EV = $100M → EV/EBITDA = 6.7x. Correct: EV = $150M → 10.0x. The stock screens 33% "cheaper" than it is. Same defect for preferred-heavy capital structures (preferred excluded from both EV and debt).
- **Blast radius:** `valuation.ev_ebitda`, `ev_to_ebitda_5y` percentile history, `net_cash_pct_mcap` (unaffected), CLI valuation table, MCP dossier `market_context`, any LLM consumer ranking "cheap" EV/EBITDA.
- **Fix & guardrail:** Parse `us-gaap:PreferredStockValue`/`MinorityInterest` instants in `xbrl.rs`, add to EV when finite. Structural guard: an `EnterpriseValue` newtype constructor that takes `(debt, preferred, minority, cash)` so the formula cannot be silently re-narrowed. Test: fixture row with `MinorityInterest = 50e6` asserting `EV/EBITDA == 10.0`, plus a golden test asserting `None` (not 0) when preferred/MI tags are absent.

### F-02 [P1] Piotroski F-Score: missing components silently score 0
- **Location:** `src/stats/forensics.rs:719-744` (`available < 6` gate at :719, then `score = [...].map(|v| i64::from(v == Some(true))).sum()` at :728-744).
- **Code vs. Standard:** Piotroski (2000) scores 9 binary tests on complete data. The code requires ≥6 available components but counts each `None` as 0 — a *data gap* is scored as a *failed test*.
- **Worked counterexample:** Healthy firm, all 9 tests would pass, but the prior-year filing lacks `cogs_usd` (margin_improving = `None`). Code: score = 8 − 1 = 8? No — margin_improving `None` → 0, and score prints **8 of 9** while `flags.rs` `piotroski_weak <= 3` is not triggered; but with 3 missing fields (e.g. `cogs`, `current_liabilities`, `diluted_shares`) the same firm scores **6/9** and its profile reads as borderline-weak despite zero economic signal. A firm with 6 available and 3 missing fields is penalized up to 3 points for absence of data.
- **Blast radius:** `piotroski.score`, `piotroski_weak` flag (`flags.rs`), CLI forensics table, MCP `get_fundamental_forensics`, contrarian-scan interpretations.
- **Fix & guardrail:** Either (a) raise the gate to all-9-must-be-present (strict), or (b) report `score` plus `available: usize` and have `flags.rs` fire `piotroski_weak` only when `available == 9` (or normalize to `score / available`). Guardrail: `PiotroskiProfile` gains `available_components` field; test asserting a profile with 2 `None` components reports `available = 7` and no flag fires when `score <= 3` is caused by missing fields.
- **Related P2 (F-12):** `forensics.rs:722-727` hardcodes the same 5-field `missing_inputs` list regardless of which fields are actually absent.

### F-03 [P1] Piotroski leverage test can compare TL/TA against Debt/TA across years
- **Location:** `src/stats/forensics.rs:664-674` (leverage closure: `Liabilities` when present, `total_debt` fallback), consumed at `:699` (`cmp_down(leverage(t), leverage(p))`).
- **Code vs. Standard:** The original F-Score compares the same leverage construct in both years. The fallback silently switches basis when one year lacks the `Liabilities` tag.
- **Worked counterexample:** Current year: TL = 900, TA = 1000 → leverage = 0.90. Prior year: `Liabilities` missing, `total_debt` = 300, TA = 1000 → leverage = 0.30. Code: 0.90 > 0.30 → `leverage_decreasing = false` (−1 point). Truth on a consistent TL/TA basis (prior TL = 850/1000 = 0.85): leverage *increased* 0.85 → 0.90 → `false` too, but with prior TL = 950 the truth flips to `true`. Either direction, the point is decided by a data-availability artifact.
- **Blast radius:** `piotroski.score` (±1), `piotroski_weak` flag, all downstream consumers.
- **Fix & guardrail:** Compute leverage on the **same basis for both years** (prefer TL/TA only when *both* have `Liabilities`; else debt/TA for both; else `None`). Test: asymmetric-fixture pair asserting `leverage_decreasing` is `None` (not a basis-flipped bool) when only one year has `Liabilities`.

### F-04 [P1] `sbc_pct_ocf` sign inversion on negative operating cash flow
- **Location:** `src/stats/forensics.rs:510-514` (`sbc_pct_ocf = sbc / ocf * 100.0`), guard at `:508` requires only `ocf.abs() > EPSILON`, not `ocf > 0`.
- **Code vs. Standard:** SBC-to-OCF burden is meaningful as a magnitude ratio; on cash-burning companies the natural presentation is SBC/|OCF| or a null, never a signed ratio that *shrinks* as the burn worsens.
- **Worked counterexample:** OCF = −50M, SBC = 100M. Code: `sbc_pct_ocf = −200.0%`. A reader (or LLM consumer) sees a *negative* ratio on the most extreme SBC-burn case and can read it as "SBC well below OCF". The `high_sbc_burn` flag (`flags.rs`, ≥50% of OCF **or** ≥15% of revenue) is incidentally still caught here by the revenue branch, but for SBC=30M/OCF=−50M → −60% the OCF branch never fires despite SBC exceeding a negative OCF.
- **Blast radius:** `sbc_fcf.sbc_pct_ocf`, `high_sbc_burn` flag reliability, MCP forensics payload, golden SaaS test (which only pins the positive-OCF path).
- **Fix & guardrail:** `sbc_pct_ocf = sbc / ocf.abs() * 100.0` with an explicit `confidence_flag: "negative_ocf_basis"` (or `Option` + null when OCF < 0). Test: `finish_sbc_fcf(ocf=-50, capex=10, sbc=30, rev=100)` asserting the burn flag fires or the ratio is nulled — not `−60.0`.

### F-05 [P1] Newest-filed-wins XBRL dedup erases as-originally-reported figures — undermining Beneish
- **Location:** `src/sources/edgar/xbrl.rs:478` (`if g.filed >= i.filed { g } else { i }`) and `:390-392` (bucket-level newest `filed_date` wins); consumed by `forensics.rs` Beneish/LVGI/Piotroski comparisons.
- **Code vs. Standard:** Beneish (1999) is explicitly a *point-in-time, as-originally-reported* detector: manipulators are caught by the pre-restatement arithmetic. The dedup prefers the latest filing for a given `(start, end, span)` — so a 10-K/A restatement silently replaces the original fact, and M-Score is computed on the *restated* series.
- **Worked counterexample:** FY2023 revenue originally $1,000M (AR $300M), restated in a 10-K/A to $1,100M (AR reclassified to $280M). Code computes DSRI/GMI/AQI on the restated pair; the accrual-boosting manipulation that triggered the restatement is partially erased before the score is computed. (No numeric error is produced on never-restated data — the formula itself is exact; the defect is vintage selection.)
- **Blast radius:** `beneish.m_score` and all 8 components, `sloan_accruals`, `piotroski`, `capital` waterfall — i.e., the entire forensic layer for any issuer with amendments.
- **Fix & guardrail:** Store both vintages (dedup key `(start, end, span, accession)`; keep the earliest-filed per period as `as_reported_*` columns) and compute Beneish on as-originally-reported values while continuing to use latest for valuation/capital. Minimum viable guard: keep a `restated: bool` flag per bucket and emit a `beneish_confidence_flag: "restated_inputs"` when any input came from an amendment (`10-K/A`, `10-Q/A`, `8-K/A`). Test: fixture with an amended FY fact asserting the as-reported value feeds the M-Score and the flag is set.

### F-06 [P1] Polymarket YES-probability assumes `outcomePrices[0]` / `clobTokenIds[0]` is "Yes"
- **Location:** `src/sources/polymarket.rs:1054-1065` (`extract_yes_prob` takes `arr.first()`); token selection likewise takes the first `clobTokenIds` element; the `outcomes` label array is not deserialized at all.
- **Code vs. Standard:** Gamma's `outcomePrices` is positionally aligned with `outcomes` (e.g. `["Yes","No"]` — but ordering is not contractually guaranteed; mis-ordered and custom-outcome markets exist).
- **Worked counterexample:** Market with `outcomes: ["No","Yes"]`, `outcomePrices: ["0.75","0.25"]` (crowd: 75% Yes). Code reports `yes_prob = 0.75` — a 50pp inversion. The CLOB path consistently buys token[0], so both paths are wrong together and no cross-check fires.
- **Blast radius:** `prediction_markets` stats, `yes_prob_pct`, `delta_*_pp`, odds-move flags (`flags.rs` ≥10pp), macro-regime consensus merge (`stats/markets.rs`), MCP `link_prediction_market` snapshots.
- **Fix & guardrail:** Deserialize `outcomes` and locate the "Yes" index; fall back to first-position only when the array is absent, emitting a confidence note. Test: gamma JSON with `outcomes: ["No","Yes"]` asserting `yes_prob == 0.25`.

### F-07 [P1] Cross-venue FOMC merge can fuse *different meetings* into one "consensus"
- **Location:** `src/stats/markets.rs:783-788` (`cross_venue_match_score`: topic+year must match, month is **not** required; token jaccard ≥ 0.55).
- **Code vs. Standard:** A cross-venue spread is only meaningful between contracts on the same question.
- **Worked counterexample:** Polymarket "Will the Fed cut rates in June?" (tokens {fed,cut,rates,june}, prob 0.40) vs Kalshi "Will the Fed cut rates in September?" (tokens {fed,cut,rates,september}, prob 0.20). Jaccard = 3/5 = 0.60 ≥ 0.55 → merged; `cross_venue_spread_pp = 20.0` is reported as venue divergence when it is a *different meeting*. Greedy matching makes this binding whenever one venue lists a month the other does not.
- **Blast radius:** `CrossVenueMacroMarket.consensus_prob_pct`, `cross_venue_spread_pp`, macro-regime divergence banner, MCP `macro_regime`.
- **Fix & guardrail:** Require extracted month equality for `topic == fed/gdp/recession` meetings (`extract_meeting_year_month` already exists at `stats/markets.rs`; reuse it in the match score, including a `month` field in the signature). Test: the June/September pair above asserting **no** merge and no spread.

### F-08 [P1] FINRA `median_90d_short_pct` silently emits 0.0 on an all-invalid sample
- **Location:** `src/stats/positioning.rs:327` (`let med_90d = median(&ratios).unwrap_or(0.0);`).
- **Code vs. Standard:** The repo's own stated invariant (`forensics.rs:6-7`, `issuers.rs` docstring) is "missing facts never coerce to 0.0". Here, when every stored row has a non-finite `finra_short_ratio` (or volumes absent and ratio non-finite), `dated_ratios` is empty while `series` is not, and the payload carries `median_90d_short_pct: Some(0.0)` with `sample_days = 0`.
- **Worked counterexample:** 60 daily rows, each `finra_short_ratio = NaN` (corrupt ingest). Output: `latest_short_pct: None`… but `median_90d_short_pct: Some(0.0)` — a fabricated median. Consumers (LLM or human) read "median short volume 0% — no shorting pressure".
- **Blast radius:** `FinraShortStats.median_90d_short_pct`, CLI short-volume table, MCP dossier; also feeds `finra_short_top_decile`/`bottom_decile` context (percentiles are `None` here, limiting flag damage).
- **Fix & guardrail:** `median_90d_short_pct: median(&ratios).map(round2)` — no `unwrap_or`. Test: rows with all-`NaN` ratios asserting `median_90d_short_pct.is_none()`.

### F-09 [P1] Filing text diffs systematically compare only the first 400 lines of a section, labeled "full"
- **Location:** `src/stats/filing_diff.rs:146-148` (`if body.len() >= 400 { break; }`), `:281` (`extraction_confidence: "full".to_string()` hardcoded).
- **Code vs. Standard:** A real 10-K Item 1A commonly runs well over 400 clean lines; a legitimately complete extraction must be labeled as truncated when capped.
- **Worked counterexample:** FY2025 risk section: 1,200 lines, new risk language concentrated in lines 500–1,200; FY2024: 350 lines. Code compares only lines 1–400 of FY2025 → `churn_pct ≈ 0`, zero added risk-keyword hits, `extraction_confidence: "full"`. The most-changed part of the filing is silently excluded from the diff.
- **Blast radius:** `SectionDiff.churn_pct`, `added_risk_keywords`, 10-K risk-factor drift signal, MCP forensics payload, LLM "materially unchanged risk section" conclusions.
- **Fix & guardrail:** Label `"truncated_head"` when the cap binds (cheap, one `bool`); raise the cap to e.g. 4,000 lines for annual sections; track `lines_examined` per side. Test: two synthetic sections of 500/400 lines with the only change at line 450 asserting a `truncated` confidence (and, post-fix, a nonzero churn).

### F-10 [P1-edge] Beneish components sign-flip when Total Assets go negative (negative book equity)
- **Location:** `src/stats/forensics.rs:798-825` (AQI/LVGI leverage = `tl / ta` guarded only by `ta.abs() > 1e-6`), `:660-674` (Piotroski ROA/leverage closures same pattern).
- **Code vs. Standard:** Ratios over a negative denominator are sign-inverted: LVGI = (TL/TA)ₜ / (TL/TA)ₜ₋₁ with TA < 0 in one year and > 0 in the other produces a *negative* LVGI, entering M-Score with coefficient +4.679 on TATA and −0.327 on LVGI as a meaningless sign.
- **Worked counterexample:** TA: −500 (current), +1,000 (prior); TL: 800/900. Leverage: −1.60 vs 0.90 → LVGI = −1.78; M-Score gets −0.327 × (−1.78) = **+0.58 bonus**, flipping borderline scores toward "manipulation window" on pure balance-sheet sign artifacts.
- **Blast radius:** `beneish.m_score` for deeply negative-equity issuers (common after repeated losses/buybacks); Piotroski ROA/turnover points for the same cohort.
- **Fix & guardrail:** Guard `ta > 0.0` (not `abs > 1e-6`) for these asset-denominated ratios, returning `None` for negative-equity issuers with a reason ("negative book equity — N/A"). Test: TA = −500 fixture asserting `beneish` is `Unavailable`/`NotApplicable`, not a computed M-Score.

### F-11 [P2] `ev_to_fcf_ttm` legacy field actually stores equity P/FCF
- **Location:** `src/sources/finnhub/fundamentals.rs` (`pfcfShareTTM` → `ev_to_fcf_ttm`, with an in-code comment acknowledging it), consumed by `src/stats/valuation.rs` FCF-yield fallback as `100 / (P/FCF)`.
- **Code vs. Standard:** Semantics are *internally consistent* (the fallback yields FCF/Price, matching the documented "(TTM OCF − |TTM CapEx|)/Market Cap"), and `skills/contrarian-scan/references/field-guide-and-fallbacks.md` discloses it. But any future consumer reading the column name as EV/FCF gets a silently different denominator.
- **Counterexample:** MC = 100, net debt = 50 → EV/FCF-basis yield ≈ 1.5x the equity-basis yield the code emits; a consumer computing "EV/EBITDA vs EV/FCF" comparisons off the column name is wrong by the net-debt wedge.
- **Fix:** rename the DB column in a migration (or add a view alias `equity_p_fcf_ttm`); test pinning `100 / stored_value == fcf_yield_pct` and asserting no code path treats it as EV-basis.

### F-12 [P2] Piotroski `Unavailable.missing_inputs` hardcodes a fixed 5-field list
- **Location:** `src/stats/forensics.rs:722-727`. Whatever is actually missing, the payload lists `net_income, ocf, total_assets, cogs, diluted_shares`. An auditor chasing the wrong tags wastes effort; the type system's audit-trail promise is weakened.
- **Fix:** collect the actual `None` component inputs. Test: input missing only `current_assets`/`current_liabilities` asserting those tags (not the hardcoded list) are reported.

### F-13 [P2] TTM-labeled metrics silently fall back to single-FY annual data
- **Location:** `src/stats/forensics.rs` (`ttm_fcf_usd`, `compute_sbc_fcf` FY fallback), `src/stats/capital.rs` (`compute_waterfall` FY fallback). Schema descriptions say "TTM"; when the trailing 4-quarter window is incomplete, annual (12-month, up to ~15 months stale) figures populate the same fields with no basis flag.
- **Counterexample:** Q3-only coverage (10-K + one 10-Q synced): `fcf_ttm_usd` = FY annual FCF, `sbc_fcf.revenue_ttm_usd` = FY revenue — labeled TTM. A consumer comparing two issuers sees "TTM" figures on different period bases.
- **Fix:** add `basis: "ttm_4q" | "latest_fy"` to these profiles and surface it in CLI/MCP. Test: fixture with FY-only coverage asserting `basis == "latest_fy"`.

### F-14 [P2] `financial_sector_ev_excluded` confidence flag documented but never emitted
- **Location:** `src/stats/valuation.rs` (schemars description for `confidence_flags` lists the value; no code path sets it — banks do get EV computed).
- **Fix & test:** either emit it when `IssuerClass::BankOrInsurer` and EV is computed, or delete the doc string. One-line either way; today it is doc-to-code drift that violates this repo's otherwise strict schema honesty.

### F-15 [P2] CFTC comments cite wrong Socrata dataset IDs
- **Location:** `src/sources/cftc.rs:9-10` — comments say TFF = `gpe5-46if`, Disaggregated = `72hh-3qpy`; the code fetches `yw9f-hn96` / `kh3c-gbw2`. If the URLs were ever "fixed" to match the comments, the cohort columns would silently break. (Verified behavior is correct as coded: merge-only storage keeps non-commercial fields Legacy-pure at `cftc.rs` `merge_legacy_and_detailed_cot`; `service/sync.rs:340` upserts only merged rows.)
- **Fix:** correct the comments; add a test asserting TFF-only rows are *not* upsertable through the sync path (structural guard for the implicit invariant that `noncomm_*` never holds Leveraged Money).

### F-16 [P2] IssuerClass REIT range (SIC 6500–6798) over-captures non-REIT real-estate SICs
- **Location:** `src/stats/issuers.rs:31`. SIC 6552 (land subdividers), 6510–6512 (real estate operators/subdividers) are classified `Reit`, suppressing FCF/ROIC/Piotroski metrics for non-REIT developers.
- **Counterexample:** A land developer (SIC 6552) with perfectly meaningful operating income and ROIC receives `NotApplicable` across the FCF frameworks — conversely no false *numbers* are produced (gating errs conservative).
- **Fix:** tighten to the actual REIT SICs (6798 plus 6500–6510 where applicable per SEC guidance) or gate on SIC + name/structure. Test: `from_sic("6552") == GeneralCorporate`.

### F-17 [P2] Insider `net_30d_usd` window is anchored to the last *trade* date, not "today"
- **Location:** `src/stats/positioning.rs:631` (window `[latest_trade_date − 29d, latest_trade_date]`).
- **Counterexample:** Last insider trade 90 days ago: the "30-day net" describes a window that closed 90 days ago. The schema says "latest cached … window" (honest), but `diff.rs` `insider_net_30d_usd_delta` and heavy-selling flag consumers can read it as current. Also note the net includes 10b5-1 plan sales (buckets separate them; the net does not).
- **Fix:** add `window_end: Option<String>` (already close: `as_of` exists) and have `flags.rs` skip the heavy-selling flag when the window end is > 14 days old. Test: txs ending 60 days ago asserting the flag does not fire.

### F-18 [P2] Form 4 joint-indirect dedup key omits owner identity
- **Location:** `src/sources/edgar/form4.rs` (dedup across accessions keyed on `(trade_date, tx_code, shares, price, normalized nature)` without `rpt_owner_cik`). Two *different* insiders reporting the same-size indirect line on the same date under an identical nature string collapse to one row.
- **Counterexample:** Two co-trustees each gifting 10,000 shares from identically-named "Family Trust" on the same day → one bucket count instead of two. Low likelihood (tests cover the intended joint-filing case), moderate impact on cluster counts (`insider_cluster_buying` needs ≥2 distinct insiders).
- **Fix:** include `rpt_owner_cik` in the cross-accession dedup key when both sides have it. Test: two-owner fixture asserting 2 rows survive.

### F-19 [P2] Polymarket `one_day_price_change` passthrough is unvalidated
- **Location:** `src/sources/polymarket.rs` (raw Gamma field stored without range/finite check, unlike every other numeric). A unit or schema change upstream flows straight into `MarketSignals`.
- **Fix:** `filter(|v| v.is_finite() && (-1.0..=1.0).contains(v))`. Test: `oneDayPriceChange: "105"` asserting `None` (or an interpreted-tokens fallback).

### F-20 [P2] Kalshi numeric price fields are assumed to be cents
- **Location:** `src/sources/kalshi/markets.rs` (`cents_or_prob` divides numeric by 100 unconditionally). Correct for today's API (cents); if Kalshi ever returns decimals in numeric fields, probabilities shrink 100x. The string-dollars path is unambiguous; tests pin cents.
- **Fix:** range-check (`<= 1.0` → probability; `> 1.0` → cents) or pin the assumption in a contract test. Low priority, documented behavior.

### F-21 [P2] `log_mad_z` propagates NaN for values ≤ −1 and silently shrinks samples
- **Location:** `src/stats/math.rs:146-153`. `ln_1p` of ≤ −1 is NaN: the target z is `Some(NaN)`; NaN series elements are silently dropped by `median()`, changing the sample without any hygiene flag. Current callers feed counts (wiki/news/chatter), so this is latent, not live.
- **Fix:** `value.ln_1p().filter(is_finite)` → `None`. Test: `log_mad_z(&[1.0, 2.0], -2.0) == None`.

### F-22 [P2] Skill doc undercounts emitted flags ("20 Factual Flags")
- **Location:** `skills/contrarian-scan/references/field-guide-and-fallbacks.md` vs `src/stats/flags.rs`. The code emits ~27 flags including the full forensics set (`sloan_accruals_high/elevated`, `beneish_m_grey_zone/manipulation_window`, `piotroski_weak`, `high_sbc_burn`, `shrine_dilution`, `ar_outpacing_sales`, `inventory_outpacing_cogs`, `compounding_moat`, `insider_exercise_financed_selling`). An LLM consumer matching flag names to the doc's table cannot map ~7 of them.
- **Fix:** regenerate the doc's flag table from the `evaluate_empirical_flags` source (or add a test asserting every emitted flag literal appears in the doc — a parity pin).

### F-23 [P2] FOMC decision dates are hardcoded through 2028 with a generic 6-week fallback
- **Location:** `src/stats/macro_metrics.rs` (schedule table + `estimated_schedule` fallback). After 2028, `is_us_federal_holiday`-based fallback dates will be *labeled* estimates — acceptable — but the hard table should carry a stale-data assertion (e.g., unit test fails when `Utc::now().year() > 2028` and no update landed). Low priority.

**P0 scan that came up clean (evidence, for the record):** earnings surprise uses `(actual−est)/|est|` with a $0.01 floor (`stats/fundamentals.rs`); Sahm threshold `>= 0.50` (`flags.rs:371-373`) matches the skill doc; `WALCL`/`WTREGEN` ÷1000 vs `RRPONTSYD` ÷1 (`sources/fred.rs`) avoids the classic 1000× net-liquidity error; Treasury TGA millions→bn matches FRED bn basis (`sources/treasury.rs`); prediction probabilities are stored 0–1 and converted to pp exactly once (`service/markets.rs:652/726` → `SnapshotMetrics.prediction_probabilities` pp → `diff.rs` pp thresholds); FINRA short *volume* ratio is never conflated with short interest anywhere in code or docs; COT net = Long−Short with %OI on combined F+O basis; insider P/S buckets exclude M/A/F/G/C and 10b5-1 buckets are separated; no double ×100 anywhere on the traced paths.

---

## 3. Methodological Assumptions & Trade-offs (require human sign-off, not bugs)

1. **Piotroski variants** (`forensics.rs`): ROA on *end-of-period* TA (original: average TA, income before extraordinary items); leverage proxy TL/TA with debt fallback (original: LT-debt ratio); `no_dilution` via weighted diluted shares with 0.5% tolerance (original: no-equity-offering); accruals as OCF > NI. All standard adaptations, but they shift scores vs. textbook implementations — decide whether "Piotroski-compatible" labeling is acceptable.
2. **ROIC NOPAT = pre-tax operating income** (documented in-code): overstates ROIC by the tax wedge (~21–25%) for profitable issuers. Either accept the label or apply a statutory-tax NOPAT.
3. **Newest-filed-wins as the general XBRL policy** (beyond F-05's Beneish-specific problem): latest restatement governs valuation/capital too. For *point-in-time* backtests this is lookahead; for a live snapshot tool it is a defensible choice — document it.
4. **Buyback efficiency share basis** (`capital.rs`): retired = Δ weighted-avg *diluted* shares; SBC issuance offsets buybacks, biasing average-price estimates upward; bounded by the net-reduction requirement. Consider end-of-period `CommonStockSharesOutstanding` instead.
5. **Split detection at exactly 2× / 0.5×** on FY share counts (`forensics.rs` dilution): a >50% genuine buyback is indistinguishable from a split; CAGR windows are then restricted to the post-split tail. Acceptable, documented in tests.
6. **EV excludes operating-lease liabilities while EBITDA includes ASC 842 rent** — internally *consistent* (adding the liability without adding rent back to EBITDA would double-penalize); finance leases are in debt ✓. Sign off explicitly so future contributors don't "fix" one side only.
7. **P/E and multiple guards `>0, ≤200`** (`valuation.rs`): legitimate trough earnings are nulled; 5y percentile history winsorizes by exclusion (drops up to 25% silently). Decide between flagging vs. nulling.
8. **Implied XBRL mcap = price × weighted-avg diluted shares** with a 15% divergence cross-check against Finnhub mcap — filing-lagged share count; multi-class issuers fall back to Finnhub. Documented; accept or use `dei:EntityCommonStockSharesOutstanding`.
9. **Sahm via FRED `SAHMREALTIME`** rather than recomputing from UNRATE — delegates vintage handling to FRED; `thresholds.md` honestly flags the 2024 false positive. Accept.
10. **2s10s "midpoint" reconstruction** from ΔDFII10 + ΔT5YIFR (10Y proxy uses a 5y5y forward breakeven) — documented approximation in-code; fine for narrative attribution, not for precise curve attribution.
11. **Prediction-market quoting conventions:** midpoint when spread ≤ 10pp/0.10, last trade otherwise; volume-weighted cross-venue consensus; ≥0.50 raw-prob sum gate; Hamilton rounding. Conservative and tested; sign off on the wide-spread→last-trade choice.
12. **ApeWisdom top-200 coverage with zero-fill absence semantics** (`retail_chatter.rs`): absence is treated as 0 mentions on sync dates — correct for rank-based data, but "no chatter" and "not covered" are indistinguishable for sub-top-200 stocks; the reason strings disclose it.
13. **`empirical_percentile` mid-rank formula** (not linear interpolation) and `ln(1+x)`-transformed MAD z-scores — robust-count-oriented choices; consistent across wiki/news/chatter/FINRA/COT.
14. **News Poisson λ floor 0.15** and dedup jaccard 0.60 (story) / 0.85 (macro headline): tuned for syndication collapse; a two-tier threshold that could be re-calibrated with real data.
15. **Insider net includes 10b5-1 plan sales** while buckets separate them; the heavy-selling flag uses discretionary buckets ✓ but `net_30d_usd` mixes both — decide whether the headline net should be discretionary-only.
16. **`expectations_gap`** = implied 10y DCF growth cell minus realized 5y FCF CAGR — forward-implied vs. historical-realized by design; the dossier labels it, consumers must not read it as a forecast error.
17. **ICSA/CCSA absolute anchors live only in `thresholds.md`** (interpretive layer, no code enforcement) — deliberate LLM-applied design; if you want deterministic regime flags, encode them.
18. **XBRL `clean_diff` rounding** of derived standalone quarters below $1M to 4 decimals — harmless for displayed scales; noted for completeness.

---

## 4. Prioritized Remediation & Test-Hardening Plan

**Order by (blast radius × fix cost):**

1. **F-02/F-12 (Piotroski partial scores)** — add `available_components`, gate the flag on completeness, fix the missing-inputs list. Property test: for every `PiotroskiProfile` with `available < 9`, `score` must be accompanied by `available` and no `piotroski_weak` flag unless economically justified.
2. **F-01 (EV + preferred/MI)** — extend the parser with the two instants; newtype `EnterpriseValue`; golden test with MI fixture (expected 10.0x, not 6.7x).
3. **F-08 (FINRA silent zero)** — one-line `Option` fix; regression test with all-NaN ratios. This also enforces the repo's own core invariant across every other `unwrap_or(0.0)` — add a `grep`-based CI check (`rg "unwrap_or\(0\.0\)" src/stats` must stay empty or annotated).
4. **F-04 (SBC sign)** — `|ocf|` denominator + basis flag; negative-OCF unit test.
5. **F-07 (cross-venue month)** — require month equality in the match score; June/September regression test.
6. **F-06 (Polymarket YES order)** — deserialize `outcomes`; mis-ordered-market test.
7. **F-09 (filing-diff truncation)** — honest confidence label now; raise cap in a second step; truncation regression test.
8. **F-03/F-10 (basis consistency / negative TA guards)** — same-basis comparisons and `ta > 0` guards; asymmetric-fixture and negative-equity fixture tests.
9. **F-05 (as-reported vintages)** — store both vintages for forensic inputs (larger change; schedule after 1–8); minimal interim: `restated_inputs` confidence flag; test with a 10-K/A fixture.
10. **Doc/type hygiene batch** — F-11 rename or alias, F-14 flag emission, F-15 comments, F-16 SIC tightening, F-22 flag-table regeneration, F-17 window-end disclosure, F-13 basis labels.

**Missing boundary/adversarial tests to add (none exist today):**
- Negative/zero denominators: negative TA (Beneish/Piotroski/ROA), negative OCF (SBC ratios), negative EPS estimates (covered ✓ in `eps_revisions` — extend to `compute_earnings_stats`), zero-volume FINRA days, empty COT windows.
- Restatements: a `10-K/A` fixture flowing through xbrl → forensics.
- Fiscal-calendar quirks: 52/53-week FY with 53-week Q4 (FY−9M gap at the 115d boundary), genuine fiscal-year-end change, transition-period 10-K/T.
- Prediction markets: multi-outcome sibling sums vs. single-contract events; resolved/halted contract filtering; crossed book (covered ✓); Polymarket outcome reordering.
- Unit pinning tests: WALCL/WTREGEN/RRPONTSYD scaling, Treasury TGA millions→bn, Kalshi cents, `yes_prob` 0–1 (snapshot pp conversion) — currently only enforced by comments and tests that assume the units.
- Property tests: `MetricValue` never coerces to 0 across all stats constructors; all percentile outputs ∈ [0, 100]; all pp-converted outputs ∈ [0, 100] for probabilities; Poisson tail ∈ [0, 1].

**Test-integrity verdict:** no tautological tests found — the sector goldens (`tests/stats_tests.rs:5364-5620`) assert independently hand-computed values (FCF 480M, CAGR 8.13%/8.21%, FCF CAGR 0.2037), and threshold tests assert literal documented constants rather than re-deriving them. The suite's main gaps are the boundary classes above, not circularity.
