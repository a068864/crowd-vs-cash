# Scratch audit notes (working file, not the deliverable)

## Pass 1 — stats/math.rs, diff.rs, mod.rs

math.rs (153 lines):
- median/mean/empirical_percentile filter non-finite values silently -> sample shrinkage unflagged (Trade-off/assumption, note in report).
- empirical_percentile: mid-rank formula, not linear interpolation — a legitimate documented choice.
- log_mad_z (math.rs:146-153): z = 0.6745*(ln(1+v)-med)/MAD over ln(1+x) transformed series. Two issues:
  - [P1] If any series value <= -1, ln_1p = NaN, median() silently drops it -> z computed over a silently different sample. If target value <= -1, result is Some(NaN) (NaN propagates through to caller). Check callers for NaN leak.
  - [Trade-off] ln(1+x) transform is only meaningful for non-negative count-like data; constant 0.6745 correct (1/1.4826).
- No variance/covariance/regression primitives here; naive mean sum (no Kahan/pairwise) — fine for typical magnitudes (Trade-off note).
- bisect_monotone: correct sign-change handling.
- rolling_dated_means: sliding windows filtered by gap constraints; returned vec loses alignment to endpoints (acceptable; check callers).

diff.rs (372 lines):
- Clean. Guards: near-zero baseline (|prev| <= 1e-9) skipped for relative moves; non-finite → treated as unavailable; fingerprint short-circuit.
- prediction_probability moves use threshold in "pp" units -> verify probabilities stored as percentages (0-100) in snapshots (check in Pass 6).

stats/mod.rs:
- Constants: WIKI_MIN_SAMPLE_DAYS=30, FINRA_MIN_SAMPLE_DAYS=20, CFTC_MIN_SAMPLE_WEEKS=26, ANALYST_MIN_COUNT=5, PREDICTION_MIN_LIQUIDITY_USD=10k, PREDICTION_MAX_SPREAD_PP=10, NEWS_VELOCITY_MIN_SAMPLE_DAYS=30, RETAIL_CHATTER_MIN_SAMPLE_DAYS=30, EPS_REVISION_MIN_SPAN_DAYS=23, VALUATION_MIN_HISTORY_POINTS=4. Check parity with skill docs (Pass 5/6).
- MetricStatus enum with data-hygiene gating — good design; verify each stats fn actually sets Thin/Missing rather than defaulting 0.

## Pass 2 — XBRL / fundamentals / forensics / valuation / capital / issuers

xbrl.rs (925 lines):
- Strong design: flow/stock separation, dedup preferring newest filed per (start,end,span), FY-Q4 derivation with 60-115d gap checks, YTD6-YTD9 standalone derivation, sign normalization (take_abs) for outflows, COALESCE upserts (never zero-overwrite), EPS units tracked via currency + "/shares".
- [Trade-off/P2] Newest-filed-wins per (start,end,span): restated values silently replace as-originally-reported figures. Beneish M-Score canonically uses as-originally-reported data; restatement-overriding can mask the very manipulation it detects. Needs explicit note/gating.
- [P1] Fiscal-year-change edge: same_fy_start tolerance ±5d handles 52/53-week drift, but a genuine fiscal-year-end CHANGE (e.g., Nov→Dec transition year) can create a ~13-month FY and 60-115d quarter gap checks may misclassify or drop the transition quarter(s); Q4=FY−9M derivation can then produce a quarter that mixes fiscal years. Graceful (skips) rather than corrupting, but silent.
- ["Q" fiscal_period bucket] for undeterminable 3M spans is stored; downstream fiscal_period matching (Q1-Q4) ignores it gracefully.

db/repo/fundamentals.rs: upserts COALESCE-preserve; no silent zero coercion. Clean.

stats/fundamentals.rs:
- earnings surprise_pct: (actual-est)/|est| guarded |est|>=0.01 -> institutional convention OK; beat/miss from derived sign. GAAP(EDGAR)-vs-nonGAAP(Finnhub) mixing not present here (earnings table is Finnhub-only) but SecFundamentalsStats shows GAAP EPS alongside -> consumer confusion risk (P2 doc).
- YoY revenue growth: guards prev>0, 330-400d prior-period window. Clean.

stats/forensics.rs (1291 lines):
- Beneish M-Score coefficients verified against Beneish (1999): -4.84 +0.920*DSRI +0.528*GMI +0.404*AQI +0.892*SGI +0.115*DEPI -0.172*SGAI +4.679*TATA -0.327*LVGI -> EXACT match; component definitions (incl. GMI=GM_{t-1}/GM_t, DEPI=deprate_{t-1}/deprate_t, AQI soft-assets, TATA=(NI-OCF)/TA) all canonical. Gated >=4 present; m_score only with all 8; banks/REITs NotApplicable.
- [P1] Piotroski partial scoring: requires >=6 available components, but missing components each silently score 0 -> penalized composite (missing data reads as failed test). Counterexample: 9 components, cogs missing -> margin_improving None->0, F-Score 1 point lower for a data gap, not economics.
- [P2] Piotroski unavailable(available<6) hardcodes a fixed 5-field missing list regardless of which fields are actually missing.
- [Trade-off] Piotroski variants: ROA on end-of-period TA (original: avg TA, income before extraordinary); leverage TL/TA with fallback debt/TA (original: LT debt); no_dilution proxy via weighted diluted shares (+0.5% tolerance) instead of equity-offering test; OCF>NI accrual variant (standard). All documented in code comments.
- [P1] Piotroski leverage cross-basis risk: leverage(t) uses TL/TA when Liabilities present, debt/TA fallback otherwise; if one year has Liabilities and the other only debt tags, leverage_decreasing compares TL/TA vs debt/TA -> apples-to-oranges, can flip the F-Score point.
- [P1] sbc_pct_ocf sign: guard requires ocf!=0 but not ocf>0. ocf=-50, sbc=100 -> sbc_pct_ocf=-200% (huge SBC on cash-burning co reads as negative ratio). Misleading sign.
- [P1-edge] LVGI when TA<0 (negative equity): tl/ta negative; lvgi ratio sign-flips; Beneish LVGI+4.679*TATA can blow up. Guards use abs()>1e-6 only.
- Sloan accruals (NI-OCF)/avg TA canonical ✓; ROIC invested capital incl. operating lease liability (documented, consistent choice); NOPAT=operating income pre-tax (documented overstatement trade-off); negative-IC rows filtered (no sign-flip ROIC) ✓; ROIIC Δ-IC guard |ΔIC|>1 ✓.
- Dilution: split detection at exactly 2x / 0.5x on FY share counts; massive real buybacks (~50%) indistinguishable -> documented approximate guard; CAGR window restricted post-split ✓. net buyback yield gated net<0 -0.5% ✓.
- TTM windows validated by 240-300d first-to-last span ✓; sum requires ALL four quarters present (no silent zero) ✓; FY fallback labeled TTM (P2: period-basis label drift in fcf_ttm_usd / waterfall_ttm / sbc profiles when FY fallback used).
- compute_sbc_fcf FY fallback: ttm fields populated from annual figures, still labeled TTM (P2).

stats/valuation.rs:
- [P1] EV = MarketCap + TotalDebt - Cash&ST Inv: omits Preferred Stock and Minority Interest. EBITDA includes 100% consolidated subsidiaries while EV excludes their claim -> EV/EBITDA understated for firms w/ minority interest (e.g., MC=100, debt=0, cash=0, MI=50, EBITDA=15: code EV/EBITDA=6.7x; correct=10x). Restricted cash excluded (correct); operating-lease liabilities excluded from EV consistently with EBITDA including rent (consistent); finance leases in debt ✓.
- implied_xbrl_mcap = price × weighted-avg diluted shares (filing-lagged share count, not actual shares outstanding); 15% divergence cross-check vs Finnhub mcap used to fall back. [Trade-off, documented]
- [P2] confidence_flags description lists 'financial_sector_ev_excluded' but code never sets it (doc drift).
- [Trade-off] P/E guard pe<=200 silently nulls (documented); series_5y stats drop outlier multiples >200 from history (<25% drop tolerated, silently winsorized by exclusion).
- ttm prefer_fy logic handles Q4-derivation tie correctly (prefers 4-quarter sum incl. derived Q4).
- Finnhub fallback for fcf_yield uses legacy ev_to_fcf_ttm which finnhub/fundamentals.rs stores as pfcfShareTTM (equity P/FCF) with explicit comment -> 100/(P/FCF)=FCF/Price consistent with documented equity yield. [P2] field name 'ev_to_fcf_ttm' no longer means EV/FCF -> naming trap for any consumer assuming EV semantics.
- pe fallback from peNormalizedTTM etc. acceptable.

stats/capital.rs:
- [P1] buyback efficiency uses weighted-average DILUTED share counts (includes SBC dilution) as the retired-share measure; avg price = buybacks/net-shrink is upward-biased when SBC issuance offsets buybacks; requires retired>0 (net reduction) bounds the error. Documented? partially ("share_count_change is net of issuance" note). Trade-off/P1-lite.
- waterfall FY fallback labeled ttm (P2, same pattern as forensics).
- refinancing coverage/leverage guards fine; spreads in pct units aligned with FRED percent feeds (verify Pass 3 unit handling).

stats/issuers.rs: MetricValue/Provenance design is exactly the structural guardrail the audit demands (no 0-coercion, sector N/A, provenance). SIC 6000-6499 bank, 6500-6798 REIT ✓ (REIT SIC is 6798; note range 6500-6798 includes some non-REIT SICs e.g. 6510-6512 REIT-like, 6770 etc are land subdivider — SIC 6552 is land/subdividers! Range catch is coarse: SIC 6552 land subdividers -> classified REIT. Minor P2 misclassification.)

Fixtures: bank/reit/retailer_leases/saas_high_sbc/industrial companyfacts.json contain the right tag sets (bank lacks InventoryNet/AR by design; retailer has OperatingLeaseLiability; saas has ShareBasedCompensation). Fixture->pipeline coverage exists (per sources_tests).

## Pass 3 — FRED / Treasury / macro_metrics / skill doc parity

- Sahm Rule: NOT computed from UNRATE; repo ingests FRED's SAHMREALTIME directly (fred.rs:130). Threshold >=0.50 applied in flags.rs:371-373 matching thresholds.md; "calm Sahm" cross-check in flags.rs narrative-vs-labor flag. [Trade-off] delegated to FRED vintage; thresholds.md honestly flags 2024 false positive. No formula to falsify in-code; parity OK.
- fred.rs: WALCL/WTREGEN (FRED: USD millions) scale_divisor 1000 -> USD bn; RRPONTSYD (FRED: USD bn) divisor 1.0 -> CORRECT (classic 1000x trap avoided; assert-style unit comment only, no test pins units).
- FRED "." missing sentinel -> parse failure -> row skipped (not stored as 0/NaN) ✓ correct.
- treasury.rs: TGA reported in USD millions -> /1000 -> USD bn, consistent with WTREGEN bn ✓; handles post-2022 'TGA Closing Balance' (open_today_bal) and legacy 'Federal Reserve Account' rows; closing-row preference per date ✓. Public debt -> USD tn ✓. parse_currency_str strips commas ✓.
- macro_metrics.rs: DERIVED_NET_LIQUIDITY join has per-series staleness limits (3-5d) and on-or-before alignment ✓; HY-IG spread in pp ✓; SOFR-IORB (pct)*100 -> bps ✓ matches thresholds.md >=10 bps trigger text; VIX/VIX3M ratio ✓; copper_gold stance: +/-10pp spread and 70/30 pct-level triggers EXACTLY match thresholds.md ✓; COT net = (Long-Short), pct_oi = net/OI*100 ✓; 2s10s 'midpoint' reconstruction: d10 proxy = dDFII10 + dT5YIFR (10Y real + 5Y5Y forward breakeven) — approximation documented in code; midpoint = d_long - d_spread/2 algebra correct.
- macro historical diff: prior-point search skips the most recent point (no self-compare), tolerance 7d/10d windows; monthly series with 30d window + 10d tolerance OK.
- FOMC dates hardcoded through 2028, then 6-week fallback labeled estimated_schedule; CPI 2nd Wed + 1bd fallback labeled estimated_schedule ✓ honest.
- capital.rs refinancing spreads_wide uses HY>5.0 consistent with thresholds.md stress >5.00% ✓ (verify exact line in capital.rs when writing report).
- ICSA/CCSA absolute anchors (<225k/<1.8M etc.) live only in thresholds.md (interpretive layer), not code — acceptable design (LLM-applied), but note that no code enforces them.

## Pass 4 — Kalshi / Polymarket / CFTC / FINRA / Form4 / positioning

Kalshi (sources/kalshi/markets.rs):
- cents_or_prob: numeric cents /100; string dollars /1 — robust; strings-only parser for refresh path pinned by tests ✓.
- extract_kalshi_prob: midpoint when spread <=0.10 and book sane; last_price fallback for wide/crossed/empty books (deliberate, tested) [Trade-off, conservative choice].
- compute_kalshi_candle_deltas: skips the current candle (no self-compare), tolerance 12h(24d)/3d(7d,14d) — markets younger than window return None ✓ correct.
- delta base = midpoint history vs current last_prob — mild basis mixing (last trade now vs candle closes) — acceptable, documented in code.
- volume_usd from Kalshi 'volume' field = USD ✓.

Polymarket (sources/polymarket.rs):
- [P1] YES-side assumption: extract_yes_prob takes outcomePrices[0] and token_id = clobTokenIds[0] without reading the 'outcomes' label array (not even deserialized). Markets with outcome ordering ["No","Yes"] would report the NO probability as yes_prob (e.g. prob 0.25 shown for a market the crowd puts at 75% YES). CLOB path consistently buys token[0] so both paths err together (consistent but wrong). Fix: match outcomes array to locate "Yes".
- midpoint history join (6h staleness), spread from CLOB, liquidity = volume USD from prices-history 'volume' (Polymarket reports volume in USD for these series) ✓; multi-outcome events carry sibling_count so downstream can drop unfair sums.
- days_to_close gating: expired -> None; is_high_signal_macro_market validates end_date in future ✓ (resolved markets can't be quoted).
- one_day_price_change passthrough: units unvalidated (Gamma returns decimal price change) [P2: unvalidated passthrough].

stats/markets.rs:
- [P1] cross-venue merge can fuse DIFFERENT meetings: signature match requires same topic+year but NOT same month; title-token jaccard >=0.55 threshold is passed by "Will the Fed cut rates in June?" (PM) vs "Will the Fed cut rates in September?" (Kalshi) -> jaccard 3/5=0.6. When venues list different months, consensus merges distinct meetings and cross_venue_spread_pp becomes a false divergence signal (e.g. June prob 0.40 vs Sept prob 0.20 -> 20pp "divergence" that is really a different question). Fix: require extracted month equality for fed/gdp-style meetings (extract_meeting_year_month already exists).
- Per-venue bucket sum requires >=0.50 raw-prob total (incomplete contract sets dropped) ✓; Hamilton largest-remainder renormalization to 100.00pp ✓ correct; cross-venue consensus volume-weighted then renormalized ✓.
- NON_MEETING_MARKERS ('before ' with trailing space) — title ending in 'before' (no trailing space) slips through [P2 cosmetic].
- is_past_fomc_meeting uses decision date < today (decision day itself still 'upcoming') ✓.
- liquid gate >=10k USD & spread <=10pp; max_abs_delta over liquid only ✓ matches PREDICTION_* constants.

CFTC (sources/cftc.rs):
- Legacy combined F+O as base; TFF/Disaggregated merged only into legacy rows, detailed-only dates DROPPED (noncomm cohort purity preserved) ✓ good design.
- [P2 doc-drift] comments cite dataset ids gpe5-46if (TFF) / 72hh-3qpy (Disaggregated) but code fetches yw9f-hn96 / kh3c-gbw2. Verify live ids; at minimum comments are stale.
- [P1-conditional] parse_cftc_tff_json writes LEVERAGED MONEY into noncomm_long/short fields; if any code path stores TFF-only rows (not merged into legacy), compute_cftc_cot_stats would present Leveraged Money as 'noncommercial'. Current sync only stores merged rows (verify in Pass 6 sync); guard is implicit, not structural.
- pct_oi denominators use combined F+O OI on both sides ✓; fast/slow nets = Money Manager - Other Reportables (TFF) / Producer-Merchant (swap side) documented ✓.

FINRA (sources/finra.rs):
- short_ratio = short_vol/total_vol, clamp[0,1], short_exempt excluded (standard convention) ✓; explicitly 'daily off-exchange short VOLUME ratio incl. market-making' — NOT short interest; ratio is split-invariant ✓; holiday calendar & eastern-time cutoff solid; 2026 fractional volume support forward-compatible (f64 parse).
- TTL/retry backoff logic careful.

Form4 (sources/edgar/form4.rs):
- Only nonDerivativeTransaction parsed -> no derivative double-counting ✓; codes P,S,A,M,F,G,C,I kept, others dropped ✓; P/S require ad_code consistency (P/D and S/A mismatches dropped) ✓; P/S require positive finite price (no missing-price value distortion) ✓; noise codes kept with usd 0.0 for classification only.
- 10b5-1: footnote-level negation detection, no document-level smearing onto unlinked lines ✓ sophisticated; amendments 4/A supersede originals (same owner+trade+code+shares/price or single-line unambiguous) ✓; joint-indirect dedup across accessions keyed WITHOUT owner identity — two different owners with same (date,code,shares,price,nature) would over-dedup [P2 low likelihood]; direct/indirect captured ✓.
- pre_tx_shares reconstruction from post + shares with sign-aware max(0) ✓.

positioning.rs:
- [P1] FINRA median_90d_short_pct silent zero: `let med_90d = median(&ratios).unwrap_or(0.0);` — when every row's ratio is non-finite (dated_ratios empty while series non-empty), median_90d_short_pct is emitted as Some(0.0) with sample_days=0 (status Thin). Violates repo's own 'missing never coerces to 0' invariant. Fix: Option propagation.
- [P2] insider net_30d_usd window anchored to LATEST TRADE DATE (window ends at last tx, may be stale by months) — labeled 'latest cached window' honestly but diff/flags consumers may read as current-30d; includes 10b5-1 plan sales in net (buckets separate them; net does not) [assumption].
- COT stats: 52w percentile w/ 26wk min, report_type-based cohort labels, nearest-prior point selection w/ tolerances, pct_oi = net/OI*100 ✓; slow/fast divergence in pp ✓.
- compute_insider_stats buckets: buys = P only, sells = S only (M/A/F/G/C excluded from usd sums) ✓; cluster counting non-overlapping anchors ✓; stake_chg uses post_tx shares with same-date post-approximation caveat documented ✓.

## Pass 5 — expectations / attention / news velocity / chatter / filing diffs / flags

eps_revisions.rs: near-zero guard |prior|<0.10, sign-crossing (p*latest<0) nulled w/ confidence_flag 'near_zero_eps_denominator', denominator |p| ✓, prior strictly < latest_date (no self-compare) ✓, 23d min span -> Thin. CLEAN.

expectations.rs: reverse-DCF via monotone bisection; Gordon g<r terminal (infinite multiple blocked at g>=r) ✓; explicit g bounds [-0.95,15] -> Unavailable outside ✓; EV-based 2-stage FCFF DCF consistent; 'expectations_gap' = implied 10y cell growth minus realized 5y fcf CAGR (documented apples/oranges, assumption to note: forward-implied vs historical-realized).

flags.rs: all flags default-DISABLED on missing data (unwrap_or(0/100) picks the non-firing side) ✓ conservative polarity; thresholds match contrarian-scan field-guide EXACTLY (wiki pctl>=90 or >=1.75x; news clusters>=4 AND pubs>=2 AND pctl>=95 AND (z>=2.5 OR poisson<=0.005); retail >=5 mentions; insider >=2 distinct / heavy >=3 sells & 0 buys; analyst >=85% / <=25%; valuation quintiles <=20/>=80; odds >=10pp; Sahm >=0.50; VIX/VIX3M >=1.00; SOFR-IORB >=10bps or >=85pctl w/ HY<=20pctl; ICSA<=35pctl).
- [P2] field-guide-and-fallbacks.md claims '20 Factual Flags' and omits forensic flags (sloan_accruals_high/elevated, beneish_grey_zone/manipulation_window, piotroski_weak, high_sbc_burn, shrine_dilution, ar_outpacing_sales, inventory_outpacing_cogs, compounding_moat, insider_exercise_financed_selling) that evaluate_empirical_flags actually emits (~27 total). Doc undercounts; LLM consumers may mis-map flag names.
- Beneish cut-offs: code uses grey > -1.78 and window > -1.49 (standard literature values; -2.22 non-manipulator cutoff not used in flags but exposed in CLI) OK.
- insider net_30d window anchored to last trade date (see Pass 4) flows into heavy-selling flag threshold 'over the latest 30d window' — if last insider trade was months ago the window is stale-labeled [assumption to disclose].

attention.rs: wiki 7d/90d robust ratios w/ median>0 guard; slug verification + co-movement audit (price/volume/news/8-K/earnings) to suppress cultural-brand spikes; Suspect status when unverified; weekend effects smoothed by 7-day windows ✓. CLEAN.

retail_chatter.rs: zero-fill from global sync dates (honest absence semantics); percentile requires >=30d AND any-mentions; log-MAD z guarded. 1->3 mention amplification blocked by >=5-mention flag gate downstream ✓. CLEAN.

news_velocity.rs: ±48h non-overlapping story clustering (jaccard 0.60 + containment 0.78, wire-chrome stripped, ticker/company tokens normalized to symbol); baseline = non-overlapping 72h blocks EXCLUDING current block ✓ no self-contamination; Poisson upper tail = exact 1 - CDF sum in log-space ✓ mathematically correct; Iglewicz-Hoaglin z (0.6745/MAD) with ln1p transform; truncation detection (25% zero-blocks w/ mean>=8 or median-0 w/ mean>=5) -> Thin; lambda floor 0.15; ratio_3d nulls on zero median (no synthetic floor) ✓; low-volume floor flag. Duplicate/syndication inflation: dedup jaccard 0.60 threshold is permissive but containment+min-tokens guards; publisher diversity required for spike flag (>=2 pubs) ✓. CLEAN overall.

filing_diff.rs:
- [P1] 400-line extraction cap: extract_section stops at 400 clean lines; large 10-K Item 1A (often 100+ pages) is silently truncated, so added/removed paragraph counts, churn_pct, and risk-keyword scans only cover the HEAD of long sections while extraction_confidence is hardcoded "full". Worked example: a 10-K whose risk section runs 1200 lines vs prior-year 400-line layout -> churn and keyword coverage systematically biased.
- TOC heading lines correctly skipped (tested); is_heading heuristics pinned by tests; risk keywords scanned only in ADDED paragraphs ✓ correct semantics.
- period_key = filing-year label (cosmetic, not fiscal year).
- jaccard_churn over paragraph SETS (frequency ignored) [assumption].

sources (finnhub earnings/news, apewisdom, social, wikipedia, text.rs):
- earnings calendar chunks non-overlapping; eps snapshots keyed (symbol, target_period, captured_date); market-wide fallback accumulation honest.
- finnhub news 90d via half-month windows w/ truncation probing + 200/call cap; passthrough of headlines w/ per-sync call cap ✓.
- apewisdom: $-prefix strip, len<=12, negative mentions filtered ✓.
- social.rs: headline_matches_ticker + company-name tokens control ticker false-positives; SA 404 cached as absence (sentinel) ✓.
- wikipedia.rs: slug resolution + non-corporate repair + spike audit endpoint; CORP_HINTS heuristic gate.
- text.rs: stopword/syndicate chrome strip, wire priority ranking (Reuters/AP/Bloomberg...), MACRO jaccard 0.85 vs story 0.60 — two-tier dedup consistent with design.
