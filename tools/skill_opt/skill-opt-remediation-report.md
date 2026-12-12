# `SkillOpt` Remediation Engineering Report (`crowd-vs-cash`)

**Date:** 2026-12-10  
**Scope:** End-to-end sequential remediation (Phases 0–4) of all four root causes documented in [`tools/skill_opt/skill-opt-report-2026-12-10.md`](./skill-opt-report-2026-12-10.md) for [`skills/expectations-audit/SKILL.md`](../../skills/expectations-audit/SKILL.md) and [`skills/macro-regime/SKILL.md`](../../skills/macro-regime/SKILL.md).

---

## 1. Executive Summary & Honest Promotion Verdict

> [!IMPORTANT]
> **Promotion Gate Decision: `SkillOpt` PATCHES NOT PROMOTED (`cvc_expectations = False`, `cvc_macro = False`).**  
> 1. Phase-1 Rust schema hardening + Stage-A parser repairs + `SKILLOPT_PROTECTED` output-slot locks lifted **`qwen4-max` `valid_unseen` Gate-1 pass rate from `5.0% -> 85.0%` (`37/40` memos)** on `cvc_expectations` and from **`10.0% -> 85.0%` (`37/40` memos)** on `cvc_macro` (`mean_hard`: `0.05 -> 0.70` and `0.10 -> 0.45`; `mean_s_jury`: `0.05 -> 0.85` and `0.095 -> 0.845`).  
> 2. However, **strict `Gate_1_StageA_Pass_Rate == 100%` on `valid_unseen` is NOT met** on either disjoint target family: `qwen4-max` remains at `85.0%` (`37/40` memos per benchmark), while `deepseek-v4-pro` remains at `5.0%` (`5/40` memos) on `cvc_expectations` and `0.0%` (`7/40` memos) on `cvc_macro`—primarily due to `10b5-1` tokenization (`'10b'`), leading-zero accession/date fragments (`'000020'`, `'12'`), and `[250, 680]` word-count overruns.  
> 3. Furthermore, within `SkillOpt` training (`remediation_v2`), **every candidate patch (`4/4` steps + Epoch-2 `slow_update`) was blocked by Pareto-floor or regression guards** (`total_accepts = 0`), leaving `best_skill.md` byte-identical to Phase-1 `seed_SKILL.md` (`0/0/20`, `p = 1.0`). Per project policy, Gate 1 was never weakened and `valid_unseen` was never tuned against. Phase-1 schema-aligned `skills/*/SKILL.md` (`1,173` / `1,152` `cl100k_base` tokens, `-85.2%` / `-85.7%` vs. pre-Phase-0 baseline) remain in place; no `SkillOpt` patch is promoted on top of them.

---

## 2. Phase 0: Empirical Gate-1 Error Taxonomy & Pre-Phase-0 Confounder Check

Executed deterministically via [`tools/skill_opt/diagnose_gate1.py`](./diagnose_gate1.py) over cached `train` + `valid_seen` rollouts only (stored in `tools/skill_opt/outputs/phase0_gate1_taxonomy.json`; `valid_unseen` strictly quarantined).

### A. Error Taxonomy Across Cached `train` + `valid_seen` Rollouts

| Benchmark | Rollout Volume (`valid_seen` / All `train`+`val`) | Memos Passing Gate-1 | Bucket A: Linter False Positives | Bucket B: Missing Pre-Computed Metrics | Bucket C: Invented Kill Criteria | Bucket D: Citation / State / Omission Violations |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: |
| `cvc_expectations` | `20` pairs (`0/20` passed) / `160` pairs (`0/160` passed) | `4/40` (`valid_seen`), `31/320` (all) | **331** (`-26`: 48, FINRA FP: 40, `-000012`: 34, `110%`: 31, directional FP: 22, score FP: 16) | **42** (`32%`: 12, `79%`: 12, `70 %`: 1+, `6x`: 1+) | **161** (`50%`: 8, `40%`: 7, `30%`: 7, `85%`: 6, `30`: 6) | **443** total (`D_lazy_or_bad_citation`: 256, `D_hallucinated_or_omission`: 148, `D_state_or_disclosure`: 39) |
| `cvc_macro` | `20` pairs (`1/20` passed) / `180` pairs (`7/180` passed) | `7/40` (`valid_seen`), `82/360` (all) | **443** (`25`: 149, `$6.1 T`: 18, `27`: 15, `36`: 14, `$6.1T`: 13, `-23`: 11, `-$20.6B`: 6, `NFCI` FP: 6) | **0** | **107** (`275k`: 26, `500`: 8, `275 k`: 7, `260k`: 4) | **140** total (`D_lazy_or_bad_citation`: 100, `D_state_or_disclosure`: 37, `D_hallucinated_or_omission`: 3) |

### B. Pre-Phase-0 Confounder Check (`git show 37a612c`, `valid_seen`, `qwen3.8-flash`)

To test whether Phase-0 prompt subtraction caused the Gate-1 collapse, full pre-subtraction `SKILL.md` files (with deleted `references/*.md` inlined) were evaluated once on `valid_seen` (`N=20` pairs):

| Reconstructed Pre-Phase-0 Skill (`37a612c`) | Tokens (`cl100k_base`) | Bytes | Paired Gate-1 % | Mean Hard | Mean Soft | `MR-Shift` % | `MR-Inv` % | `PoLL` Jury Mean |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `pre_expectations_SKILL.md` | 7,958 | 27,690 | 5.0% (`1/20`) | 0.050 | 0.030 | 7.14% | 0.0% | 0.050 |
| `pre_macro_SKILL.md` | 8,076 | 26,154 | 0.0% (`0/20`) | 0.000 | 0.000 | 0.0% | 0.0% | 0.000 |

**Conclusion:** Pre-Phase-0 prompts failed at `95%–100%` under the same `valid_seen` Gate-1 contract. Subtraction was not the cause; structural Stage-A linter false positives, uncomputed payload ratios, invented kill thresholds, and omitted state disclosures were the root cause.

---

## 3. Phase 1: Rust Schema Hardening, Stage-A Parser Repairs & `valid_seen` Gate

### A. Rust Additions (`src/mcp.rs`, `src/stats/macro_metrics.rs`, `src/stats/mod.rs`, `src/service/dossier.rs`, `tests/contract_goldens.rs`)

1. **Bucket-B Pre-Computed Ratios & Deltas (`McpTickerDossier` in `src/mcp.rs`):**
   - `McpValuation.pb_discount_to_book_pct: Option<f64>`
   - `McpValuation.ev_to_mcap_x: Option<f64>`
   - `McpQuality.sbc_pct_fcf: Option<f64>`
   - `McpInsiders.ins_net_90d_usd: Option<f64>`
2. **Deterministic Verdict Locks, Disclosures & Boundary Anchors (`src/mcp.rs`, `src/stats/macro_metrics.rs`):**
   - `pub fn fred_level_band_anchors(series_id: &str) -> Option<&'static str>` added in [`src/stats/macro_metrics.rs`](../../src/stats/macro_metrics.rs#L1009) and re-exported in [`src/stats/mod.rs`](../../src/stats/mod.rs).
   - Emitted `allowed_verdicts: Vec<String>`, `mandatory_disclosures: Vec<String>`, and `falsification_anchors: Vec<String>` on both `McpTickerDossier` and `McpMacroRegime`.
   - Added budget-preserving helpers `sync_dossier_disclosures` / `trim_dossier_once` and `sync_macro_disclosures` / `trim_macro_once` in [`src/mcp.rs`](../../src/mcp.rs), maintaining MCP compact JSON payloads `<= 5,800` bytes (verified via `tests/contract_goldens.rs`; exported macro bases `5,721–5,796` B preserve all `11` `fred_series` intact).
3. **Clippy Lint Hygiene (`src/service/dossier.rs`):**
   - Replaced `(fps.len() == 1).then(|| fps.into_iter().next().unwrap().to_string())` at [`src/service/dossier.rs:2033`](../../src/service/dossier.rs#L2033) with an `if fps.len() == 1 { fps.into_iter().next().map(str::to_string) } else { None }` block to satisfy `-D clippy::unwrap-used`.
4. **Regenerated Corpus SHA-256 Manifest (`SEED = 20261210`, `tools/skill_opt/data/manifest.sha256.json`):**
   - `cvc_expectations`: `train` (`60`) `dc7665a1c3db704af700668e8fd7673a0f7e116eeb82760311a6526d27707e41`, `val` (`20`) `b1eb9ee05623ad198e9bfafc63a9a254f35bbdc6caf66df185ec173978c90236`, `test` (`20`) `d13b2f4d0566bc5d4a62d96f47c4cdef61c7766554fe3d5025c22e6094979b5d`.
   - `cvc_macro`: `train` (`60`) `122e5f03161af7f0ffc4674b11a358eebd9f671a65ac8c357a9348c60f3735f0`, `val` (`20`) `b3e505242673d578e5d92bacbf6f4d15d4af533b89ff88b5134c166ce6c8720a`, `test` (`20`) `5728b7efea9c1df1f9da7db670e96da00f842aeb15fe01ef20b4aaa26d246f47`.

### B. Stage-A Bucket-A Parser Fixes (`tools/skill_opt/verifiers/stage_a.py`) & Contract Tightening

- Fixed genuine Bucket-A parser bugs without weakening hallucination checks (locked by `test_stage_a_bucket_a_regression_guards` in [`tools/skill_opt/tests/test_ci_contracts.py`](./tests/test_ci_contracts.py)):
  - Payload string/ID suffix stripping (`25-bp`, `ASC-842`, `10b-5`), `HH:MM:SS`, `'27` horizon literals, pre-2020 reference years, FRED unit scaling (`$6.1T`, `-$20.6B`, `-7k`), space-separated thousands, `k/M/B/T` suffix parsing inside `cap_reasons`/`mechanical_rule_confounder`/`falsification_anchors`, negative rounding parity, trailing URL punctuation, case-insensitive `contract_id`/source citations, negated FINRA disclaimer (`not short interest`, `≠`, `!=`), comma-negated score/advisory disclaimers, cell-isolated calm-series checks, header-shadowing fix in `_extract_labeled_fields`, and `Medium` -> `Moderate` conviction alias.
- Tightened `SKILLOPT_PROTECTED` slots in `skills/expectations-audit/SKILL.md` (`1,173` tokens, `4,221` B) and `skills/macro-regime/SKILL.md` (`1,152` tokens, `4,251` B), requiring verbatim copying of `allowed_verdicts`, `mandatory_disclosures`, `falsification_anchors`, and 4-line structured footers (`Classification:` / `Regime:`, `Conviction:`, `Primary_Falsifier:`, `Degraded_Legs:`).
- Fixed CLI override application order in `tools/skill_opt/scripts/eval_only.py` so `--extractor-model` and `--judge-models` override YAML defaults cleanly.

### C. `valid_seen` Gate-1 Progression & Student Calibration (`N=20` Pairs)

| Evaluation Stage | Student Target Model | Benchmark | Paired Gate-1 % | Mean Hard | Mean Soft | `MR-Shift` % | `MR-Inv` % | `PoLL` Jury Mean |
| :--- | :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| Pre-remediation baseline | `qwen3.8-flash` | `cvc_expectations` | 0.0% (`0/20`) | 0.000 | — | — | — | — |
| Phase-1 (`phase1_gate_v2`) | `qwen3.8-flash` | `cvc_expectations` | 25.0% (`5/20`) | 0.250 | 0.2476 | 28.57% | 16.67% | 0.245 |
| Phase-1 (`phase1_gate_v3`) | **`deepseek-v4.1-flash`** | `cvc_expectations` | **80.0% (`16/20`)** | **0.800** | **0.7977** | **85.71%** | **66.67%** | **0.795** |
| Pre-remediation baseline | `qwen3.8-flash` | `cvc_macro` | 5.0% (`1/20`) | 0.048 | — | — | — | — |
| Phase-1 (`phase1_gate_v2`) | `qwen3.8-flash` | `cvc_macro` | 30.0% (`6/20`) | 0.200 | 0.2192 | 23.08% | 14.29% | 0.250 |
| Phase-1 (`phase1_gate_v3`) | **`deepseek-v4.1-flash`** | `cvc_macro` | **80.0% (`16/20`)** | **0.550** | **0.6497** | **69.23%** | **57.14%** | **0.655** |

Mandatory Phase-1 Gate (`>= 75%` paired, `>= 85%` single-memo on `valid_seen`) **PASSED** on `deepseek-v4.1-flash`, which was promoted to training student in `configs/*/default.yaml` (disjoint from `qwen4-max` optimizer and `glm-5.2` / `glm-5.3` / `qwen4-max` extractor/jury).

---

## 4. Phase 2: `SkillOpt` Mechanics Hardening

Implemented in [`tools/skill_opt/verifiers/stage_a.py`](./verifiers/stage_a.py), [`tools/skill_opt/verifiers/scorer.py`](./verifiers/scorer.py), [`tools/skill_opt/envs/common.py`](./envs/common.py), [`tools/skill_opt/scripts/train.py`](./scripts/train.py), and `tools/skill_opt/configs/*/default.yaml`:

1. **Physical Protected-Region Splicing:** Wrapped `Update`, `Compress`, and `slow_update` (`run_slow_update`, `inject_empty_slow_update_field`, `replace_slow_update_field`, `_strip_all_slow_update_fields`) so optimizers only see and mutate text inside `SKILLOPT_TRAINABLE_START .. SKILLOPT_TRAINABLE_END`, with immutable protected prefix and suffix deterministically spliced back in Python.
2. **Decoupled Continuous `train` Gradient:** In `train_mode=True` (`train` rollouts / `slow_update` only), replaced the binary Gate-1 cliff with:
   $$\text{Score}_{\text{train}} = 0.35 \cdot S_{\text{G1\_soft}} + 0.40 \cdot S_{\text{MR}} + 0.25 \cdot S_{\text{Jury}} - P_{\text{len}}$$
   so Gate 2 and Gate 3 always execute during training. In `train_mode=False` (`valid_seen` selection & `valid_unseen` holdout), kept the hard multiplicative Gate-1 filter ($\mathbb{I}[\text{Gate}_1 = \text{PASS}]$), `force_accept = False`, `gate1_pass_rate >= baseline`, and the Per-Stratum Pareto Floor (`<= 5%` drop on any stratum).
3. **Token Budget Ceiling (`Optimize -> Distill`):** Raised ceiling from `seed_tokens` (`1,101`/`1,142`) to `SKILL_MAX_TOKENS = 1350`, set zero penalty (`P_len = 0`) for `SKILL_PENALTY_FREE_TOKENS = 1250` and `[250, 680]` memo word counts, and wired a post-training lossless compression pass targeting `SKILL_DISTILL_TARGET_TOKENS = 1150` gated by `valid_seen` Pareto regression checks.

---

## 5. Phase 3: Gate-3 `c3` Jury Recalibration & Rubric Isolation

1. **Atomic Binary Predicates (`tools/skill_opt/verifiers/jury.py`):** Rewrote `_EXP_JURY_SYSTEM` (`c1, c3, c5`) and `_MAC_JURY_SYSTEM` (`c1..c4`) into observable binary checks. For `cvc_macro` predicate `c3`, checks explicitly whether prediction-market odds (when cited) carry BOTH resolution horizon/date AND liquidity/spread qualification (or explicit omission/degradation disclosure when illiquid/missing).
2. **Rubric Isolation Barrier:** Updated `_ABSTRACT_CODES["macro-regime"]["c3"] = "MISSING_HORIZON_OR_LIQUIDITY_QUALIFIER"` and added `test_phase3_rubric_isolation_barrier_zero_ngram_overlap` verifying zero 3-gram leakage from `_EXP_JURY_SYSTEM`/`_MAC_JURY_SYSTEM` into `_ABSTRACT_CODES`.
3. **Balanced 16-Memo Calibration (`outputs/phase3_jury_cal/balanced_report_v2.json` — `8` unedited `valid_seen` macros + `8` single-predicate ablations):**

| Calibration Cohort / Panel | Krippendorff's $\alpha$ (Overall) | Mean Pairwise Cohen's $\kappa$ | Predicate `c3` $\alpha$ | Per-Item $\alpha$ (`c1..c5`) | Flagged Noisy (`< 0.50`) |
| :--- | ---: | ---: | ---: | :--- | :--- |
| **Before** (`valid_seen` baseline, `cvc_macro`) | 0.2840 | 0.2051 | **-0.1111** | `c1=1.0, c2=1.0, c3=-0.1111, c4=1.0, c5=1.0` (`glm-5.3` $\kappa = 0.0$) | `["c3"]` |
| **After — Panel A** (`qwen4-max, glm-5.3, glm-5.2`) | **0.9045** | **0.9052** | **1.0000** | `c1=1.0, c2=0.627, c3=1.0, c4=0.733, c5=1.0` | `[]` |
| **After — Panel B** (`deepseek-v4-pro, ds4.1-flash, glm-5.3`) | **0.8207** | **0.8217** | **1.0000** | `c1=1.0, c2=0.5087, c3=1.0, c4=0.4405, c5=1.0` | `[]` on `c3` |

---

## 6. Phase 4: `SkillOpt` Training Summary, Unified Diff & Rejected Edit Log

Training ran with `optimizer = qwen4-max`, `target = deepseek-v4.1-flash`, `extractor = glm-5.2`, `jury = [qwen4-max, glm-5.3, glm-5.2]`, `num_epochs = 2`, `steps_per_epoch = 2`, `batch_size = 30`.

- **`cvc_expectations` (`remediation_v2/cvc_expectations`):** `wall = 2,971.1s`, `2,453` model calls, `8,014,753` total tokens. Baseline `valid_seen` `hard = 0.8000`, `soft = 0.8000`. All 4 training steps + Epoch-2 `slow_update` cleared token headroom (`1,191–1,316 <= 1,350`) with **zero `token_budget_exceeded` blocks** and completed full `valid_seen` evaluations:
  - **Step 1 (`1,306` tok, `g1=0.85, hard=0.85, soft=0.7548`):** Tightened archetypes, attention/FINRA flow, anchored kill criteria; rejected by Pareto floor on `bank`, `industrial`, `retailer_leases`, `saas_high_sbc`, `ticker_anonymization`.
  - **Step 2 (`1,216` tok, `g1=0.75, hard=0.70, soft=0.7180`):** Focused regime/stance on positioning vs fundamentals; rejected by `gate1_regression (0.75 < 0.80)` + 4 Pareto floors.
  - **Step 3 (`1,316` tok, `g1=0.80, hard=0.80, soft=0.6944`):** Enforced deterministic verdict order for noise invariance; rejected by 6 Pareto floors.
  - **Step 4 (`1,191` tok, `g1=0.80, hard=0.75, soft=0.7700`):** Tightened FINRA daily short volume phrasing; rejected on `retailer_leases`, `saas_high_sbc`, `ticker_anonymization`.
  - **Epoch-2 `slow_update` (`1,239` tok, `g1=0.90, hard=0.90, soft=0.9000`):** Reached `1.000` across 5/7 strata (`bank, industrial, reit, retailer_leases, ticker_anonymization`), rejected by `pareto_floor_regression[saas_high_sbc]: 0.5000 < 1.0000 - 0.05`.
- **`cvc_macro` (`remediation_v2/cvc_macro`):** `wall = 3,062.2s`, `2,505` model calls, `9,229,387` total tokens. Baseline `valid_seen` `hard = 0.8000`, `soft = 0.8200`. All 4 training steps + Epoch-2 `slow_update` cleared token headroom (`1,215–1,316 <= 1,350`):
  - **Step 1 (`1,316` tok, `g1=1.00, hard=0.70, soft=0.6820`):** Cleared 100% Gate-1 on `valid_seen`; rejected on `regime_conflict` and `sub_threshold_noise` Pareto floors.
  - **Step 2 (`1,290` tok, `g1=0.80, hard=0.65, soft=0.6440`):** Rejected by `gate1_regression (0.80 < 0.85)` + 3 Pareto floors.
  - **Step 3 (`1,218` tok, `g1=0.95, hard=0.75, soft=0.8240`):** Beat baseline `soft` (`0.8240 > 0.8200`), reached `degraded_data=1.0` & `regime_conflict=0.9029`, rejected by `pareto_floor_regression[sub_threshold_noise]: 0.5943 < 0.9143 - 0.05`.
  - **Step 4 (`1,241` tok, `g1=0.90, hard=0.75, soft=0.8100`):** Rejected by `sub_threshold_noise` Pareto floor (`0.6857 < 0.8643`).
  - **Epoch-2 `slow_update` (`1,215` tok, `g1=0.70, hard=0.40, soft=0.5200`):** Rejected by `gate1_regression` + all 3 Pareto floors.

### Accepted Unified Diff (`seed_SKILL.md -> best_skill.md`)

```diff
--- a/tools/skill_opt/envs/cvc_expectations/skills/seed_SKILL.md
+++ b/tools/skill_opt/outputs/remediation_v2/cvc_expectations/best_skill.md
(no differences; 1,173 cl100k_base tokens, 4,221 bytes; byte-identical to skills/expectations-audit/SKILL.md)

--- a/tools/skill_opt/envs/cvc_macro/skills/seed_SKILL.md
+++ b/tools/skill_opt/outputs/remediation_v2/cvc_macro/best_skill.md
(no differences; 1,152 cl100k_base tokens, 4,251 bytes; byte-identical to skills/macro-regime/SKILL.md)
```

---

## 7. Phase 4: Single-Shot `valid_unseen` Holdout Scorecard (`N=20` Pairs per Run)

Because Phase-1 corpus regeneration added new deterministic Rust fields under fixed `SEED = 20261210` with identical stratum counts (`cvc_macro` matched `20/20` episode IDs; `cvc_expectations` matched `6/20` exact episode IDs across the 7 strata), the table below reports **Pre-Remediation (`2026-12-10` report) vs. Remediated (`best_skill.md == Phase-1 seed_SKILL.md`)** and paired sign tests cleanly.

### A. Disjoint Target Model Family Matrix (`valid_unseen`)

| Skill | Target Model (Disjoint Extractor / Jury) | Version | Tokens | Gate-1 Pair % (Memos) | `MR-Shift` % | `MR-Inv` All % | `MR-Inv` Ticker-Anon % | Jury Mean | Mean Soft / Hard | Inter-Judge $\alpha$ | Paired Sign vs Pre (`W/L/T`, $p$) | Strict Promotion (`G1==100%`) |
| :--- | :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | :--- | :--- |
| `cvc_expectations` | `qwen4-max` (`ds4.1-flash` / `ds-pro, ds-flash, glm-5.3`) | Pre-Rem | 1,101 | 5.0% (`13/40`) | 7.14% | 0.0% | 0.0% | 0.050 | 0.050 / 0.050 | 1.0000 | — | — |
| `cvc_expectations` | `qwen4-max` (`ds4.1-flash` / `ds-pro, ds-flash, glm-5.3`) | **Remediated** | 1,173 | **85.0% (`37/40`)** | **85.71%** | **33.33%** | **33.33%** | **0.850** | **0.760 / 0.700** | **1.0000** | `n=6` hard `5/0/1` (`0.03125`), jury `6/0/0` (`0.01563`) | **FAIL** (`85% < 100%`); Ph1==Best `0/0/20` (`p=1.0`) |
| `cvc_expectations` | `deepseek-v4-pro` (`glm-5.2` / `qwen4-max, glm-5.3, glm-5.2`) | Pre-Rem | 1,101 | 0.0% (`0/40`) | 0.0% | 0.0% | 0.0% | 0.000 | 0.000 / 0.000 | `N/A` | — | — |
| `cvc_expectations` | `deepseek-v4-pro` (`glm-5.2` / `qwen4-max, glm-5.3, glm-5.2`) | **Remediated** | 1,173 | 5.0% (`5/40`) | 7.14% | 0.0% | 0.0% | 0.045 | 0.048 / 0.050 | 0.1635 | `n=6` hard `1/0/5` (`0.50`) | **FAIL** (`5% < 100%`) |
| `cvc_macro` | `qwen4-max` (`ds4.1-flash` / `ds-pro, ds-flash, glm-5.3`) | Pre-Rem | 1,142 | 10.0% (`12/40`) | 7.69% | 14.29% | `N/A` | 0.095 | 0.098 / 0.100 | 1.0000 | — | — |
| `cvc_macro` | `qwen4-max` (`ds4.1-flash` / `ds-pro, ds-flash, glm-5.3`) | **Remediated** | 1,152 | **85.0% (`37/40`)** | **46.15%** | **42.86%** | `N/A` | **0.845** | **0.608 / 0.450** | 0.3227* | `n=20` hard `7/0/13` (`0.00781`), jury `16/0/4` (`1.53e-5`) | **FAIL** (`85% < 100%`); Ph1==Best `0/0/20` (`p=1.0`) |
| `cvc_macro` | `deepseek-v4-pro` (`glm-5.2` / `qwen4-max, glm-5.3, glm-5.2`) | Pre-Rem | 1,142 | 0.0% (`0/40`) | 0.0% | 0.0% | `N/A` | 0.000 | 0.000 / 0.000 | `N/A` | — | — |
| `cvc_macro` | `deepseek-v4-pro` (`glm-5.2` / `qwen4-max, glm-5.3, glm-5.2`) | **Remediated** | 1,152 | 0.0% (`7/40`) | 0.0% | 0.0% | `N/A` | 0.000 | 0.000 / 0.000 | `N/A` | `n=20` `0/0/20` (`1.0`) | **FAIL** (`0% < 100%`) |

*\*High-prevalence Krippendorff $\alpha$ note on `cvc_macro_qwen4max`: across all `34` memos evaluated by Gate-3 (`170` judge-predicate triplets), raw judge unanimity was `96.5%` (`164/170`, with `c2=1.0`, `c5=1.0`, `c3` `(0,0,0)` & `(1,1,1)` in `31/34` memos), while `c1` (`33/34` `(1,1,1)`) and `c4` (`32/34` `(1,1,1)`) hit near-zero expected disagreement ($D_e \approx 0$).*

### B. Per-Stratum Breakdown (`qwen4-max` & `deepseek-v4-pro`, `valid_unseen`)

- **`cvc_expectations` (`qwen4-max`, Remediated):** `industrial` (`n=2`, G1 `100%`, soft `1.000`, MR `1.000`, jury `1.000`), `reit` (`n=2`, G1 `100%`, soft `1.000`, MR `1.000`, jury `1.000`), `saas_high_sbc` (`n=3`, G1 `100%`, soft `1.000`, MR `1.000`, jury `1.000`), `retailer_leases` (`n=3`, G1 `100%`, soft `0.800`, MR `0.6667`, jury `1.000`), `degraded_data` (`n=4`, G1 `75.0%`, soft `0.750`, MR `0.750`, jury `0.750`), `bank` (`n=3`, G1 `66.67%`, soft `0.4667`, MR `0.3333`, jury `0.6667`), `ticker_anonymization` (`n=3`, G1 `66.67%`, soft `0.4667`, MR `0.3333`, jury `0.6667`).
- **`cvc_expectations` (`deepseek-v4-pro`, Remediated):** `industrial` (`n=2`, G1 `50.0%`, soft `0.480`, MR `0.500`, jury `0.450`); all other 6 strata `0.0%` Gate-1.
- **`cvc_macro` (`qwen4-max`, Remediated):** `regime_conflict` (`n=7`, G1 `100%`, soft `0.5657`, MR `0.2857`, jury `0.9857`), `sub_threshold_noise` (`n=7`, G1 `85.71%`, soft `0.600`, MR `0.4286`, jury `0.8571`), `degraded_data` (`n=6`, G1 `66.67%`, soft `0.6667`, MR `0.6667`, jury `0.6667`).
- **`cvc_macro` (`deepseek-v4-pro`, Remediated):** `0.0%` paired Gate-1 across all 3 strata (`degraded_data`, `regime_conflict`, `sub_threshold_noise`).

### C. Exact Residual Gate-1 Failures on `valid_unseen`

1. **`qwen4-max` (only `3/40` memo failures per benchmark):**
   - `cvc_expectations` (`3/40`): `exp_016` mutated (`ungrounded numeric values: ['7', '90']`), `exp_042` base (`ungrounded [CONFIRMED: ...] citation: Piotroski 9, Beneish -2.8433, Sloan -6.72`), `exp_073` mutated (`ungrounded numeric values: ['50%', '10%']`).
   - `cvc_macro` (`3/40`): `mac_047` mutated (`word count 18` truncated API response + omitted disclosures), `mac_058` mutated (`word count 793 > 680`), `mac_086` base (`ungrounded numeric values: ['580', '-600']`).
2. **`deepseek-v4-pro` (`35/40` `cvc_expectations` failures; `33/40` `cvc_macro` failures):**
   - `cvc_expectations`: repeated `10b5-1` tokenization producing `'10b'` (`8+` memos), leading-zero accession fragments `'000020'`/`'000012'`/`'000086'`/`'000084'` (`5+` memos), `'12'`, `1` FINRA conflation, `1` word count `694 > 680`, and `1` ungrounded `[CONFIRMED: Form 4]`.
   - `cvc_macro`: repeated `'12'` numeral matches (`10+` memos, e.g., date/period fragments), word count `689–702 > 680` (`3` memos), ungrounded small integers `'14'`, `'8'`, `'13'`, `'27'`, `'25'`, and citations (`Copper OI, Gold OI`, `derived net liquidity`).

---

## 8. Final Verification Suite & Cross-Runtime Manifests

All checks executed cleanly after the final code edit (`src/service/dossier.rs:2033`):

- **`cargo clippy --all-targets -- -D warnings`:** `0` warnings (`Finished dev profile in 9.72s`).
- **`cargo test --release -j 2`:** **`414` passed, `0` failed, `1` ignored (`perf_bench`)** across all binaries:
  - `src/lib.rs`: `204 passed, 0 failed`
  - `src/main.rs`: `0 passed, 0 failed`
  - `tests/cli_tests.rs`: `5 passed, 0 failed`
  - `tests/contract_goldens.rs`: `7 passed, 0 failed`
  - `tests/db_tests.rs`: `16 passed, 0 failed`
  - `tests/manifest_tests.rs` (verifies parity across `.claude-plugin/plugin.json`, `plugin.json`, `gemini-extension.json`, `.mcp.json`, and `mcp.json`): `4 passed, 0 failed`
  - `tests/perf_bench.rs`: `0 passed, 0 failed, 1 ignored`
  - `tests/service_and_signals_tests.rs`: `21 passed, 0 failed`
  - `tests/sources_tests.rs`: `65 passed, 0 failed`
  - `tests/stats_tests.rs`: `92 passed, 0 failed`
- **`tools\skill_opt\.venv\Scripts\pytest.exe tools/skill_opt/tests/ -v`:** **`10 passed in 1.53s, 0 failed`** (`test_manifest_sha256_and_disjoint_splits`, protected regions, Stage-A regression guards, Phase-2 splicing/headroom/soft train gradient, Phase-3 zero 3-gram rubric-isolation test).
