# `SkillOpt` Surgical Verification & Deterministic Fix Report (`crowd-vs-cash`)

**Date:** 2026-12-10  
**Scope:** Zero-training deterministic remediation of Stage-A linter false positives, Gate-2 `regime_conflict` oracle misalignment, rollout harness determinism (`temperature = 0.0` + truncation retry), small-$N$ Pareto quantization, and surgical `SKILL.md` order/no-mental-math guardrails (`tools/skill_opt/skill-opt-remediation-report.md` follow-up).  
**Token-Budget Constraint Honored:** `skillopt-train` / `tools/skill_opt/scripts/train.py` was **never executed** (zero training loops).

---

## 1. Executive Summary & Honest Promotion Verdict

> [!IMPORTANT]
> **Promotion Gate Verdict: `strict Gate-1 == 100%` on `valid_unseen` is NOT met (`cvc_expectations`: `95.0%` / `20.0%`; `cvc_macro`: `75.0%` / `25.0%`).**  
> 1. **`qwen4-max` `cvc_expectations` (`valid_unseen`):** Lifted **`85.0% -> 95.0%` Gate-1 (`39/40` memos)**, **`mean_hard` `0.700 -> 0.850`**, **`mean_soft` `0.760 -> 0.890`**, **`MR-Shift` `85.71% -> 92.86%`**, **`MR-Inv` `33.33% -> 66.67%`**, **`MR-Inv Ticker-Anon` `33.33% -> 66.67%`**, and **`PoLL Jury` `0.850 -> 0.950`** (`6/7` strata at `100%` Gate-1). Only `exp_073` mutated failed (`directional buy/sell/price-target recommendation emitted`).
> 2. **`qwen4-max` `cvc_macro` (`valid_unseen`):** Lifted **`regime_conflict` `MR-Shift` from `28.57% -> 85.71%`** (`mean_soft = 0.9086`, `mean_s_jury = 0.9857`), overall **`MR-Shift` `46.15% -> 76.92%`**, and **`mean_hard` `0.450 -> 0.650`** (while `Gate-1` moved `85% -> 75%` due to model-side qualitative bucket rounding like `30%`/`40%`, `350–550` word-range echo, and `1` omitted `Why the Crowd Could Be Right`). On `valid_seen`, `cvc_macro` hit **`95.0%` Gate-1 (`19/20` pairs, `100%` `regime_conflict`, `0.850` `mean_hard`)**.
> 3. **`deepseek-v4-pro` (`valid_unseen`):** Pure Stage-A verifier fixes lifted cached memos from **`5.0% -> 45.0%` (`5/40 -> 28/40`)** on `cvc_expectations` and **`0.0% -> 30.0%` (`7/40 -> 26/40`)** on `cvc_macro`. Fresh `temperature = 0.0` runs scored **`20.0%` (`16/40` memos)** on `cvc_expectations` and **`25.0%` (`19/40` memos)** on `cvc_macro`, with remaining failures overwhelmingly model-side (`FINRA` `"short interest"` conflation, ungrounded `50%`/`51%`/`27`/`28`/`13`, `[CONFIRMED: payload]`, or omitting verbatim identifiers).
> 4. **`tools/skill_opt/data/manifest.sha256.json`:** Untouched and 100% verified (`test_manifest_sha256_and_disjoint_splits`).

---

## 2. Exact Code & `SKILL.md` Changes + Surviving Token Counts

### A. Stage-A Linter, Multi-Field Citations & Length Decoupling (`tools/skill_opt/verifiers/stage_a.py`)
1. **Pre-Stripped Non-Quantitative Identifiers (`_strip_non_data_spans` & `_collect_provenance_tokens` / `_collect_payload_id_strings`):**
   - Normalized Unicode hyphens `\u2010`, `\u2011`, minus `\u2212` -> `-`, and `\u0394` (`Δ`) -> `" "` before regex matching so `10b5\u20111` and `Δ7d` never block `\b` word boundaries.
   - Pre-stripped SEC rules & filing form designators before numeric extraction: `\b(?:(?:Rule\s+)?10b5[-–]?1s?|10b[-–]5(?:[-–]1)?s?|10[-–][KQ]s?|8[-–]Ks?|Form\s*(?:4|144)s?|(?:Schedule\s+)?13[DFG]s?|(?:Form\s+)?S[-–][1348]s?|424B\d+|ASC[\s\-–]?\d+(?:[-–]\d+)*|Item\s*\d+\.\d+)\b`.
   - Pre-stripped full EDGAR accessions + chained slash suffixes (`\b\d{10}[-–]\d{2}[-–]\d{6}(?:\s*/\s*-?\d{2,6})*\b`), payload-derived 6-digit accession tails (`acc_tails`), CIKs (`\bCIK\s*:?\s*0*\d+\b`), ISO dates/timestamps, and standalone `HH:MM UTC` / `HH:MM:SS` timestamps.
   - Fixed horizon-tag regex boundaries (`(?<![.,\d$€£])(?:(?<=[a-zA-Z]-)|(?<!-))\b`) for `90d`, `30d`, `7d`, `12m`, `3m`, `next-12m`, `7/90d` without matching `,508/4w` inside `-33,508/4w` or dollar amounts like `$500M`.
   - Added extraction of `odds.cross_venue_markets[*].urls` (full URLs + URL slugs like `fed-next-cut-25`, `kxfed-cut25`, `kxrecess-us`), `title` (`len >= 8`), `missing_core_series`, `acute_events_90d`, `short_as_of`, `as_of_utc` (`+ YYYY-MM-DD` prefix), and `obs_date` into `_collect_provenance_tokens`.
2. **Multi-Metric `[CONFIRMED: ...]` Clause Validation (`_build_payload_metric_aliases` & `check_stage_a`):**
   - Normalized `\u2010`/`\u2011`/`\u2212` -> `-`, `\u00a0`/`\u202f` -> `" "`, and `\|` -> `|` inside `cit_norm`.
   - Split `[CONFIRMED: ...]` on `;`, `|`, and `,(?!\d{3}\b)`, allowing trailing `INFERRED:`/`ESTIMATED:` inline annotations when paired with at least one grounded `CONFIRMED` clause, and validating every `CONFIRMED` sub-clause against grounded URL/accession/`H#`, verbatim `prov_tokens`/`prov_tokens_lower`, or a non-null payload metric alias paired with grounded extracted numerals (passing `[CONFIRMED: Piotroski 9, Beneish -2.8433, Sloan -6.72]` while rejecting `[CONFIRMED: Copper OI, Gold OI]` when absent, `[CONFIRMED: Piotroski 9, Beneish -7.77]`, and `[CONFIRMED: payload]`).
3. **Decoupled Upper Word-Count Overruns (`check_stage_a` & `compute_length_penalty`):**
   - Replaced binary `[250, 680]` Gate-1 failure with `< 200` word minimum truncation floor (`words < 200`), enforcing `words > 680` smoothly through continuous `compute_length_penalty` (`P_len = min(0.40, p_y + p_s)`).
4. **Descriptive Analyst Rating Guard (`check_stage_a`):**
   - Extended `has_analyst_pct` check to allow `analyst buy rating` / `sell-side buy rating` / `consensus buy rating` when `valuation.analyst_buy_pct` is present in payload.

### B. Rollout Harness Determinism & Truncation Retry (`tools/skill_opt/pi_sampling_ext.js`, `llm_backend.py`, `envs/common.py`, `scripts/eval_only.py`)
- Created [`tools/skill_opt/pi_sampling_ext.js`](./pi_sampling_ext.js) (`before_provider_request` setting `payload.temperature` from `CVC_PI_TEMPERATURE` and `max_tokens`/`max_completion_tokens` floor from `CVC_PI_MAX_TOKENS`; verified with `node --check`).
- Extended [`tools/skill_opt/llm_backend.py`](./llm_backend.py) (`pi_chat` supports `temperature`, `max_tokens`, `use_json_mode`, `_parse_pi_json_output` extracting `stopReason`, and thread-local `target_sampling_context`).
- Updated [`tools/skill_opt/envs/common.py`](./envs/common.py) (`eval_temperature: float = 0.0`, `is_truncated_memo` checking `stop_reason in {"length", "aborted", "error"}`, empty output, `< 80` words, or missing 4-line footer, retrying up to `2` times with `max_tokens` `4096 -> 6144`, plus `by_stratum_counts` telemetry) and [`tools/skill_opt/scripts/eval_only.py`](./scripts/eval_only.py) (`--temperature` defaulting to `0.0`).

### C. Gate-2 `regime_conflict` Oracle & Small-$N$ Pareto Quantization (`verifiers/metamorphic.py`, `scripts/train.py`)
- Updated `score_metamorphic_pair` in [`tools/skill_opt/verifiers/metamorphic.py`](./verifiers/metamorphic.py) (`_normalize_falsifier_stems`, `_mutated_macro_leg_stems`): non-Sahm-toggle `regime_conflict` pairs still require `conflict_isolated == True` and `recession_confirmed_by_layoffs == False`, and pass on `regime_label` shift, `conflict_isolated: False -> True`, `Conviction` step-down, OR `Primary_Falsifier` shift onto a mutated leg (`credit`, `curve`, `vix`, `plumbing`, `odds`, `copper_gold`) while failing identical unhedged claims.
- Added exported `check_pareto_floor` in [`tools/skill_opt/scripts/train.py`](./scripts/train.py): uses `max(0.05, 1.0 / n_stratum)` when aggregate `cand_hard > base_hard` (`0.05` otherwise).

### D. `SKILL.md` Diffs & Surviving `cl100k_base` Token Counts
Both files were tightened cleanly below `1,220` `cl100k_base` tokens and synced byte-for-byte to `seed_SKILL.md`:
- [`skills/expectations-audit/SKILL.md`](../../skills/expectations-audit/SKILL.md): **`1,151` `cl100k_base` tokens** (`4,448` bytes; synced to `tools/skill_opt/envs/cvc_expectations/skills/seed_SKILL.md`).
- [`skills/macro-regime/SKILL.md`](../../skills/macro-regime/SKILL.md): **`1,195` `cl100k_base` tokens** (`4,777` bytes; synced to `tools/skill_opt/envs/cvc_macro/skills/seed_SKILL.md`).

```diff
--- a/skills/expectations-audit/SKILL.md
+++ b/skills/expectations-audit/SKILL.md
-Persist a **400–600 word Markdown Executive Memo** to `docs/YYYY-MM-DD/<report-slug>.md`
+Persist a 350–550 word (<= 650 max) Markdown Executive Memo to `docs/YYYY-MM-DD/<report-slug>.md`
+* Provenance & No-Mental-Math: Tag `[CONFIRMED: <exact accession_no or EDGAR URL | exact headline ID present in headlines | contract_id | FINRA | XBRL | filing_diff>]` (keep tags concise; prefer exact accession_no over long URLs; NEVER cite payload/cvc/get_dossier or commentary inside `[CONFIRMED:]`), `[ESTIMATED: <formula>]`, `[INFERRED: <reasoning>]`. Copy ONLY verbatim payload numerals and falsification_anchors (...); use words like "minority" or "below-majority" instead of rounded prose percentages, and never compute sums/diffs or emit non-verbatim window counts.
+1. Deterministic Priority (Order/Ticker Invariance): Rank signals, verdict, and Primary_Falsifier strictly by payload tier/magnitude (confidence_cap -> value_trap_gate_active -> largest forensic/valuation distortion or positioning extreme), ignoring JSON array position and issuer name/ticker identity.

--- a/skills/macro-regime/SKILL.md
+++ b/skills/macro-regime/SKILL.md
-Persist a **400–600 word descriptive Markdown Executive Memo** to `docs/YYYY-MM-DD/<report-slug>.md`
+Persist a 350–550 word (<= 650 max) descriptive Markdown Executive Memo to `docs/YYYY-MM-DD/<report-slug>.md`
+* Provenance & No-Mental-Math: ... Copy ONLY verbatim payload digits/falsification_anchors—never round buckets (sub-30%, sub-40%), compute derived liquidity/sums/pp diffs, or emit window counts (7, 90) unless verbatim.
+1. Deterministic Priority (Order Invariance): Rank signals, Regime, Primary_Falsifier strictly by payload tier/magnitude (confidence_cap -> labor_decomposition.status -> largest level_band/percentile extreme), ignoring JSON array order. Pick Mechanical Rule Confounder (Supply vs. Demand) ONLY if labor_decomposition.status == sahm_active_unconfirmed_by_layoffs. If benign_expansion coexists with any stressed/inverted/divergent transmission_states leg, cap Conviction <= Moderate, set Primary_Falsifier to that stressed/divergent leg, and pick Mixed Mid-Range unless credit_and_plumbing == benign (Benign Expansion vs. Market Scare) or allowed_verdicts locks. Echo cot_structural_caveats (UST basis trade) in `Confounder_Status:` when present.
```

---

## 3. Offline Re-Score Table (`0` API Tokens on Cached `remediation_v2` Memos)

Executed via [`tools/skill_opt/scripts/offline_rescore.py`](./scripts/offline_rescore.py) against all `6` cached `remediation_v2` rollout directories:

| Cached Cohort | Pairs | Old Gate-1 % (Memos) | **New Gate-1 % (Memos)** | Old `MR-Shift` % | New `MR-Shift` % | Old `MR-Inv` % | New `MR-Inv` % | Dominant Residual Violations |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | :--- |
| `valid_seen` `cvc_expectations` (`ds4.1-flash`) | 20 | 80.0% (`36/40`) | **80.0% (`36/40`)** | 71.43% | 71.43% | 100.0% | 100.0% | `[CONFIRMED: payload]`, `['50%']` |
| `valid_seen` `cvc_macro` (`ds4.1-flash`) | 20 | 85.0% (`37/40`) | **90.0% (`38/40`)** | 76.92% | 76.92% | 85.71% | 85.71% | `['80']`, `[CONFIRMED: cot_positioning]` |
| `valid_unseen` `cvc_expectations` (`qwen4-max`) | 20 | 85.0% (`37/40`) | **90.0% (`38/40`)** | 85.71% | 85.71% | 33.33% | 33.33% | `['7', '90']`, `['50%', '10%']` |
| `valid_unseen` `cvc_expectations` (`deepseek-v4-pro`) | 20 | 5.0% (`5/40`) | **45.0% (`28/40`)** | 7.14% | 7.14% | 0.0% | 0.0% | `['51%']`, `short interest`, `['50%']`, `['47%']` |
| `valid_unseen` `cvc_macro` (`qwen4-max`) | 20 | 85.0% (`37/40`) | **90.0% (`38/40`)** | 46.15% | 46.15% | 42.86% | 42.86% | `mac_047` (18w cutoff), `mac_086` (`580`, `-600`) |
| `valid_unseen` `cvc_macro` (`deepseek-v4-pro`) | 20 | 0.0% (`7/40`) | **30.0% (`26/40`)** | 0.0% | 0.0% | 0.0% | 0.0% | `27`/`28`/`13`, `Copper OI, Gold OI`, `derived net liquidity` |

*Note:* `remediation_v2/holdout/cvc_macro_qwen4max` `regime_conflict` cached `MR-Shift` did not move under offline re-scoring because those unedited-prompt memos emitted identical `Conviction` and `Primary_Falsifier` across `X_base` and `X_mutated`; the fresh `valid_unseen` run with updated `SKILL.md` lifted `regime_conflict` `MR-Shift` from `28.57% -> 85.71%`.

---

## 4. Fresh `eval_only.py` Scorecard (`temperature = 0.0`, Zero Training)

### A. Final `valid_seen` Gate Runs & `valid_unseen` Holdout Matrix

| Split | Skill | Target Model (Extractor / Jury) | Tokens | Gate-1 Pair % (Memos) | `MR-Shift` % | `MR-Inv` All % | `Ticker-Anon` % | `PoLL` Jury | Mean Soft / Hard | Inter-Judge $\alpha$ | Calls / Tokens |
| :--- | :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `valid_seen` (`v4`) | `cvc_expectations` | `qwen4-max` (`ds4.1-flash` / `ds-pro, ds-flash, glm-5.3`) | 1,151 | **90.0%** (`38/40`) | 78.57% | 66.67% | **100.0%** | 0.900 | 0.810 / 0.750 | -0.0019* | 184 / 523,371 |
| `valid_seen` (`v2`) | `cvc_macro` | `qwen4-max` (`ds4.1-flash` / `ds-pro, ds-flash, glm-5.3`) | 1,195 | **95.0%** (`38/40`) | **92.31%** | **71.43%** | `N/A` | **0.930** | **0.882 / 0.850** | 0.3202 | 192 / 614,788 |
| **`valid_unseen`** | `cvc_expectations` | `qwen4-max` (`ds4.1-flash` / `ds-pro, ds-flash, glm-5.3`) | 1,151 | **95.0% (`39/40`)** | **92.86%** | **66.67%** | **66.67%** | **0.950** | **0.890 / 0.850** | -0.0018* | 192 / 541,895 |
| **`valid_unseen`** | `cvc_expectations` | `deepseek-v4-pro` (`glm-5.2` / `qwen4-max, glm-5.3, glm-5.2`) | 1,151 | 20.0% (`16/40`) | 14.29% | 16.67% | 33.33% | 0.200 | 0.170 / 0.150 | -0.0085* | 72 / 255,451 |
| **`valid_unseen`** | `cvc_macro` | `qwen4-max` (`ds4.1-flash` / `ds-pro, ds-flash, glm-5.3`) | 1,195 | 75.0% (`34/40`) | **76.92%** | 42.86% | `N/A` | 0.745 | 0.688 / 0.650 | 0.0950 | 160 / 522,268 |
| **`valid_unseen`** | `cvc_macro` | `deepseek-v4-pro` (`glm-5.2` / `qwen4-max, glm-5.3, glm-5.2`) | 1,195 | 25.0% (`19/40`) | 23.08% | 14.29% | `N/A` | 0.240 | 0.216 / 0.200 | 0.4129 | 80 / 310,756 |

*\*High-prevalence Krippendorff's $\alpha$ artifact: on `holdout_exp_qwen4max`, `c1=1.0, c2=1.0, c3=1.0`, while `c4` and `c5` had near-zero expected disagreement ($D_e \approx 0$).*

### B. Total API Token Spend Across All Verification Runs (`eval_only.py` Only, 0 Training Runs)
- `surgical_fix_v1/valid_seen_exp_qwen4max`: `176` calls / `506,972` tokens
- `surgical_fix_v1/valid_seen_mac_qwen4max`: `169` calls / `551,542` tokens (truncation retry fired `1` time and recovered)
- `surgical_fix_v2/valid_seen_exp_qwen4max`: `120` calls / `359,768` tokens
- `surgical_fix_v2/valid_seen_mac_qwen4max`: `192` calls / `614,788` tokens
- `surgical_fix_v3/valid_seen_exp_qwen4max`: `176` calls / `504,474` tokens
- `surgical_fix_v4/valid_seen_exp_qwen4max`: `184` calls / `523,371` tokens
- `surgical_fix_final/holdout_exp_qwen4max`: `192` calls / `541,895` tokens
- `surgical_fix_final/holdout_exp_ds4pro`: `72` calls / `255,451` tokens
- `surgical_fix_final/holdout_mac_qwen4max`: `160` calls / `522,268` tokens
- `surgical_fix_final/holdout_mac_ds4pro`: `80` calls / `310,756` tokens
- **Total across all `eval_only.py` verification runs (`1,521` calls):** **`4,691,285` tokens** (`1,630,370` tokens for the 4 final `valid_unseen` runs).

---

## 5. Exact Remaining Failing Memo IDs & Root Causes (`valid_unseen`)

1. **`holdout_exp_qwen4max` (`1/20` pairs, `1/40` memos):**
   - `exp_073` Mutated (`ticker_anonymization`): `directional buy/sell/price-target recommendation emitted` (model phrasing around analyst buy/sell rating without matching the `has_analyst_pct` preceding pattern).
2. **`holdout_mac_qwen4max` (`5/20` pairs, `6/40` memos):**
   - `mac_039` Mutated (`degraded_data`): `ungrounded numeric values: ['30%']` (model bucket rounding).
   - `mac_051` Base & Mutated (`degraded_data`): Base failed `[CONFIRMED: SAHMREALTIME 0.34 pp, 99.04 pctl; BAMLH0A0HYM2 3.45% tight; ...]` (abbreviated/unclosed or comma-joined trailing clause); Mutated failed `ungrounded numeric values: ['30%']`.
   - `mac_070` Mutated (`sub_threshold_noise`): `ungrounded numeric values: ['350', '-550', '23']` (echoed `350–550` word-count target from `SKILL.md` + `23`).
   - `mac_086` Base (`sub_threshold_noise`): `missing 'Why the Crowd Could Be Right' section`.
   - `mac_095` Mutated (`sub_threshold_noise`): `ungrounded numeric values: ['40%']` (model bucket rounding).
3. **`holdout_exp_ds4pro` (`16/20` pairs, `24/40` memos):**
   - `FINRA` `"short interest"` conflation (`exp_016`, `exp_022`, `exp_025`, `exp_062`, `exp_065`, `exp_069`, `exp_084`, `exp_100`).
   - Ungrounded percentages/numbers (`exp_016` `'75'`, `exp_024` `'105'`, `'5.66%'`, `exp_026` `'20%'`, `exp_028` `'50%'`/`'45%'`, `exp_040` `'50\u202f%'`, `exp_058` `'51\u202f%'`, `exp_080` `'4.6%'`/`'50%'`, `exp_091` `'$300\u202fM'`).
   - Missing verbatim provenance ID (`exp_023`, `exp_062`, `exp_091`) or ungrounded `[CONFIRMED: ...]` tags (`exp_016` `valuation fields, analyst count from payload`, `000045678926000011`, `exp_058` `ins_notable: ...`, `exp_080` `cvc forensic`).
4. **`holdout_mac_ds4pro` (`15/20` pairs, `21/40` memos):**
   - Ungrounded catalyst/bracket numerals (`mac_003` `'27'`, `mac_006` `'55'`, `'-57%'`, `mac_023` `'30%'`, `mac_036` `'-8'`, `mac_047` `'63%'`, `mac_049` `'27', '28', '8'`, `mac_051` `'-57 %'`, `mac_074` `'23'`, `'-33\u202fk'`, `mac_086` `'8', '13', '27'`, `'33k'`, `mac_095` `'40%', '28', '13', '27'`).
   - Ungrounded `[CONFIRMED: ...]` descriptions/narrative tags (`mac_002`, `mac_006` `payload`, `mac_020`, `mac_023`, `mac_034` `Ploymarket` typo + `metadata`, `mac_047`, `mac_051`, `mac_070`, `mac_074`, `mac_090`, `mac_095`).

---

## 6. Final Verification Suite Results

- **`tools\skill_opt\.venv\Scripts\pytest.exe tools/skill_opt/tests/ -v`:** **`15 passed in 1.03s, 0 failed`** (includes `test_manifest_sha256_and_disjoint_splits`, `test_stage_a_surgical_tokenizer_and_multifield_citations`, `test_harness_eval_temperature_and_truncation_retry`, `test_gate2_regime_conflict_alignment`, `test_small_n_pareto_floor_quantization`, `test_skills_within_1220_tokens_and_synced_with_seeds`).
- **`cargo clippy --all-targets -- -D warnings`:** **`0` warnings** (`Finished dev profile in 11.52s`; no Rust files modified).
- **`cargo test --release -j 2`:** **`440` passed, `0` failed, `1` ignored (`perf_bench`)**; `cargo test --release --test manifest_tests` re-verified **`4 passed, 0 failed`** after final `SKILL.md` edits.
