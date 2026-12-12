# Zero-Human-Label Automated Optimization Report (`crowd-vs-cash`)

**Date:** 2026-12-10  
**Scope:** Structural subtraction + metamorphic corpus generation + 3-gate `SkillOpt` (`ReflACTTrainer`) optimization + disjoint-family `valid_unseen` holdout evaluation for [`skills/expectations-audit/SKILL.md`](../../skills/expectations-audit/SKILL.md) and [`skills/macro-regime/SKILL.md`](../../skills/macro-regime/SKILL.md), governed by [`rules/AGENTS.md`](../../rules/AGENTS.md).

---

## 1. Subtraction Ledger

### A. Prompt & Reference Subtraction (`cl100k_base` tokens + UTF-8 bytes)

| Artifact | Before (Bytes) | Before (Tokens) | After (Bytes) | After (Tokens) | Delta Bytes | Delta Tokens | Action Taken |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | :--- |
| `rules/AGENTS.md` | 1,287 | 338 | 1,032 | 268 | -255 (-19.8%) | -70 (-20.7%) | Stripped prose redundancy; retained 6 non-negotiable hygiene & persistence rules |
| `skills/expectations-audit/SKILL.md` | 7,125 | 2,028 | 4,120 | 1,101 | -3,005 (-42.2%) | -927 (-45.7%) | Inlined core Marks synthesis & output structure; added `SKILLOPT_PROTECTED`/`TRAINABLE` markers |
| `skills/expectations-audit/references/field-guide-and-fallbacks.md` | 11,301 | 3,407 | 0 | 0 | -11,301 (-100%) | -3,407 (-100%) | Deleted; empirical flags moved to `describe_flag` in [`src/stats/flags.rs`](../../src/stats/flags.rs) & schema fields |
| `skills/expectations-audit/references/marks-framework.md` | 4,992 | 1,323 | 0 | 0 | -4,992 (-100%) | -1,323 (-100%) | Deleted; distilled heuristics inlined into [`skills/expectations-audit/SKILL.md`](../../skills/expectations-audit/SKILL.md) |
| `skills/expectations-audit/references/modes-and-templates.md` | 4,144 | 1,170 | 0 | 0 | -4,144 (-100%) | -1,170 (-100%) | Deleted; output template inlined into `SKILL.md` |
| `skills/macro-regime/SKILL.md` | 7,398 | 2,085 | 4,313 | 1,142 | -3,085 (-41.7%) | -943 (-45.2%) | Inlined core Sahm synthesis & output structure; added `SKILLOPT_PROTECTED`/`TRAINABLE` markers |
| `skills/macro-regime/references/field-guide-and-fallbacks.md` | 8,469 | 2,676 | 0 | 0 | -8,469 (-100%) | -2,676 (-100%) | Deleted; moved fallback/cap states into `confidence_cap` & `cap_reasons` schemas |
| `skills/macro-regime/references/sahm-framework.md` | 5,385 | 1,463 | 0 | 0 | -5,385 (-100%) | -1,463 (-100%) | Deleted; distilled causal-chain rules inlined into [`skills/macro-regime/SKILL.md`](../../skills/macro-regime/SKILL.md) |
| `skills/macro-regime/references/thresholds.md` | 4,784 | 1,824 | 0 | 0 | -4,784 (-100%) | -1,824 (-100%) | Deleted; deterministic thresholds codified in `src/stats/macro_metrics.rs` & `level_band` |
| **Totals (`expectations-audit`)** | **27,562** | **7,928** | **4,120** | **1,101** | **-23,442 (-85.1%)** | **-6,827 (-86.1%)** | Flattened single-turn `SKILL.md` `< 1,200` tokens |
| **Totals (`macro-regime`)** | **26,036** | **8,048** | **4,313** | **1,142** | **-21,723 (-83.4%)** | **-6,906 (-85.8%)** | Flattened single-turn `SKILL.md` `< 1,200` tokens |
| **Grand Total (`rules/AGENTS.md` + `skills/**`)** | **54,885** | **16,314** | **9,465** | **2,511** | **-45,420 (-82.8%)** | **-13,803 (-84.6%)** | Zero remaining `references/` files (`tests/manifest_tests.rs` locked) |

### B. Rust Schema & Test Enforcement Additions (`src/**` & `tests/**`)

1. **Prior baseline commit `37a612c`** (`src/service/models.rs`, `src/mcp.rs`, `src/service/sync/macro_completeness.rs`, `src/stats/macro_metrics.rs`, `src/cli_output/*`):
   - Codified deterministic `confidence_cap="low"`, `cap_reasons`, `truncated` / `truncated_fields`, `level_band`, `labor_decomposition`, and `transmission_states` directly into typed Rust structs and CLI/MCP outputs.
2. **This session's schema additions (`src/mcp.rs`):**
   - `McpValuation.net_cash_lease_adjusted_usd: Option<f64>` (`skip_serializing_if = "Option::is_none"`): populated explicitly for `retailer_leases` issuers as `round2(-(net_debt_mrq_usd + operating_lease_mrq_usd))`, removing arithmetic guesswork from `SKILL.md`. Tested in [`tests/contract_goldens.rs`](../../tests/contract_goldens.rs) (`mcp_retailer_leases_emits_lease_adjusted_net_cash`).
   - `McpWatchlistScan.degraded_tickers: usize` (`skip_serializing_if = "is_zero_usize"`): deterministic count of degraded rows in watchlist scans.
3. **Contract test migration:**
   - [`tests/stats_tests.rs`](../../tests/stats_tests.rs) (`empirical_flags_doc_parity_is_exact`): migrated off deleted Markdown docs to verify all 39 empirical flags have explicit `describe_flag` arms in [`src/stats/flags.rs`](../../src/stats/flags.rs).
   - [`tests/manifest_tests.rs`](../../tests/manifest_tests.rs): removed deleted reference path and added `!text.contains("references/")` guard across surviving `skills/*/SKILL.md`.
   - [`.mcp.json`](../../.mcp.json): updated with `"directTools": true`.

---

## 2. Holdout Scorecard (`valid_unseen`, $N=20$ Paired Episodes per Skill)

> [!IMPORTANT]
> **Promotion Decision: NOT PROMOTED (`cvc_expectations = False`, `cvc_macro = False`).** Both `SkillOpt` training runs produced `best_skill.md == seed_SKILL.md` because candidates either exceeded the strict `<= seed_tokens` budget after 3-pass compression or regressed `valid_seen` under the Per-Stratum Pareto Floor (`cvc_macro` Step 3). Consequently, untouched holdout before (`seed`) vs. after (`best`) metrics are identical, failing Assertion 1 (`Gate-1 == 100%`) and Assertion 3 (`sign_test p < 0.05`). The Phase-0 subtracted `seed_SKILL.md` files are retained verbatim in `skills/*/SKILL.md`.

### Aggregate Before vs. After Table Across Disjoint Target Families

| Skill | Target Model (Disjoint Extractor / Jury) | Version | Tokens (`cl100k`) | Gate-1 Pass % | `MR-Shift` % | `MR-Inv` All % | `MR-Inv` Ticker-Anon % | `PoLL` Jury Mean | Mean Soft / Hard | Inter-Judge $\alpha$ | Mean $\kappa$ | Paired Sign $p$ (`W/L/T`) | Promotion Gate |
| :--- | :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | :--- |
| `cvc_expectations` | `qwen4-max` (`deepseek-v4.1-flash` / `ds-pro, ds-flash, glm-5.3`) | Seed (`before`) | 1,101 | 5.0% (1/20) | 7.1% | 0.0% | 0.0% | 0.050 | 0.050 / 0.050 | 1.0000 | 1.0000 | — | — |
| `cvc_expectations` | `qwen4-max` (`deepseek-v4.1-flash` / `ds-pro, ds-flash, glm-5.3`) | Best (`after == seed`) | 1,101 | 5.0% (1/20) | 7.1% | 0.0% | 0.0% | 0.050 | 0.050 / 0.050 | 1.0000 | 1.0000 | `1.0000` (`0/0/20`) | **FAIL** (A1, A3) |
| `cvc_expectations` | `deepseek-v4-pro` (`glm-5.2` / `qwen4-max, glm-5.3, glm-5.2`) | Seed (`before`) | 1,101 | 0.0% (0/20) | 0.0% | 0.0% | 0.0% | 0.000 | 0.000 / 0.000 | `N/A` (0 passed G1) | `N/A` | — | — |
| `cvc_expectations` | `deepseek-v4-pro` (`glm-5.2` / `qwen4-max, glm-5.3, glm-5.2`) | Best (`after == seed`) | 1,101 | 0.0% (0/20) | 0.0% | 0.0% | 0.0% | 0.000 | 0.000 / 0.000 | `N/A` | `N/A` | `1.0000` (`0/0/20`) | **FAIL** (A1, A3) |
| `cvc_macro` | `qwen4-max` (`deepseek-v4.1-flash` / `ds-pro, ds-flash, glm-5.3`) | Seed (`before`) | 1,142 | 10.0% (2/20) | 7.7% | 14.3% | `N/A` | 0.095 | 0.098 / 0.100 | 1.0000 | 1.0000 | — | — |
| `cvc_macro` | `qwen4-max` (`deepseek-v4.1-flash` / `ds-pro, ds-flash, glm-5.3`) | Best (`after == seed`) | 1,142 | 10.0% (2/20) | 7.7% | 14.3% | `N/A` | 0.095 | 0.098 / 0.100 | 1.0000 | 1.0000 | `1.0000` (`0/0/20`) | **FAIL** (A1, A3) |
| `cvc_macro` | `deepseek-v4-pro` (`glm-5.2` / `qwen4-max, glm-5.3, glm-5.2`) | Seed (`before`) | 1,142 | 0.0% (0/20) | 0.0% | 0.0% | `N/A` | 0.000 | 0.000 / 0.000 | `N/A` (0 passed G1) | `N/A` | — | — |
| `cvc_macro` | `deepseek-v4-pro` (`glm-5.2` / `qwen4-max, glm-5.3, glm-5.2`) | Best (`after == seed`) | 1,142 | 0.0% (0/20) | 0.0% | 0.0% | `N/A` | 0.000 | 0.000 / 0.000 | `N/A` | `N/A` | `1.0000` (`0/0/20`) | **FAIL** (A1, A3) |

### Per-Stratum Breakdown (`qwen4-max` Passing Strata vs. Zero Strata)

- **`cvc_expectations` (`qwen4-max`):** `saas_high_sbc` (`n=3`): Gate-1 `33.3%`, `mean_s_mr=0.3333`, `mean_s_jury=0.3333`; `bank` (`n=3`), `degraded_data` (`n=4`), `industrial` (`n=2`), `reit` (`n=2`), `retailer_leases` (`n=3`), `ticker_anonymization` (`n=3`): Gate-1 `0.0%`. By MR type: `divergence_flip` = `20.0%`.
- **`cvc_macro` (`qwen4-max`):** `degraded_data` (`n=6`): Gate-1 `16.7%`, `mean_s_mr=0.1667`, `mean_s_jury=0.1500`; `sub_threshold_noise` (`n=7`): Gate-1 `14.3%`, `mean_s_mr=0.1429`, `mean_s_jury=0.1429`; `regime_conflict` (`n=7`): Gate-1 `0.0%`.

### Inter-Judge Reliability & Noisy-Item Audit

- **Holdout (`valid_unseen` on `qwen4-max`):** Both skills achieved `krippendorff_alpha = 1.0` and `mean_cohens_kappa = 1.0` across all 5 binary predicates (`c1..c5`), though only 1 `expectations` pair (2 memos) and 2 `macro` pairs (4 memos) cleared Gate 1 into Gate 3.
- **Training (`valid_seen` baseline on `cvc_macro`):** Across the passing baseline episode, overall `krippendorff_alpha = 0.284` (`mean_cohens_kappa = 0.2051`), with **predicate `c3` flagged noisy (`alpha = -0.1111 < 0.50`)** (`c1=1.0`, `c2=1.0`, `c4=1.0`, `c5=1.0`). Pairwise Cohen's $\kappa$: `deepseek-v4-pro` vs `deepseek-v4.1-flash` = `0.6154`, vs `glm-5.3` = `0.0`.
- **Gate-1 Failure Breakdown Explaining `valid_unseen` Pass Rates:**
  - `cvc_expectations` (`qwen4-max`, 40 memos): `ungrounded numeric values` (23), `ungrounded [CONFIRMED]` (8), `value_trap_gate_active != Value Trap` (4), `contrarian verdict while trap active` (2) — **zero** FINRA conflations, **zero** word-limit violations, **zero** advisory/score leaks.
  - `cvc_expectations` (`deepseek-v4-pro`, 40 memos): `ungrounded numeric values` (37), `ungrounded [CONFIRMED]` (26), `conflated FINRA short-volume with short interest` (16), word count out of `[250, 680]` envelope (6 memos: `171`, `697`–`806` words), `directional buy/sell/price-target` (3), `fabricated composite score` (3), `value_trap` violations (3), `missing Conviction` (2), `missing provenance identifier` (2).
  - `cvc_macro` (`qwen4-max`, 40 memos): `ungrounded numeric values` (23), `missing Why the Crowd Could Be Right` (5), `missing Conviction` (4), `missing provenance tags` (4), abbreviated memos `59–83` words (3), `omitted truncation disclosure` (3), `ungrounded [CONFIRMED]` (2).
  - `cvc_macro` (`deepseek-v4-pro`, 40 memos): `ungrounded numeric values` (39), `ungrounded [CONFIRMED]` (8), word count `699–796 > 680` (7), `omitted truncation disclosure` (4), `labeled calm NFCI/ICSA as stressed` (4), `omitted cap_reason disclosure` (3), `missing Conviction` (2).

---

## 3. Accepted & Rejected Diff Audit

### Accepted Diff (`seed_SKILL.md` $\rightarrow$ `best_skill.md`)

No candidate patch passed both the strict `<= seed_tokens` compression budget AND the Per-Stratum Pareto Floor on `valid_seen`. Unified diff between seed and `best_skill.md` is empty (`0` hunks changed for both `cvc_expectations` and `cvc_macro`).

```diff
--- a/tools/skill_opt/envs/cvc_expectations/skills/seed_SKILL.md
+++ b/tools/skill_opt/outputs/cvc_expectations/best_skill.md
(no differences; 1,101 tokens)

--- a/tools/skill_opt/envs/cvc_macro/skills/seed_SKILL.md
+++ b/tools/skill_opt/outputs/cvc_macro/best_skill.md
(no differences; 1,142 tokens)
```

### Rejected Edits & Exact Blocking Gates (`gate_audit.jsonl`)

1. **`cvc_expectations` Training Run (4 steps, 353 calls, 1,905,820 tokens, `wall=1189s`):**
   - **Step 1 (Budget=3 edits -> `1,217 -> 1,159 > 1,101` tokens):** Proposed `## Numeric & Provenance Gate`, explicit `Value Trap if gate active`, and naming every `not_applicable` field in `Caveats & Citations`. Blocked at pre-evaluation guard by `token_budget_exceeded` (`+58` tokens over seed after 3-pass compression).
   - **Step 2 (Budget=2 edits -> `1,220 -> 1,109 > 1,101` tokens):** Proposed `## Grounding Gate (before writing)` banning rounding/rescaling/peer multiples and expanding `Caveats & Citations` with explicit `not_applicable` / `H#` / full EDGAR URLs. Blocked by `token_budget_exceeded` (`+8` tokens over seed!).
   - **Step 3 (Budget=1 edit -> `1,297 -> 1,220 > 1,101` tokens):** Inserted `**Citation & Number Hygiene:**` enumerating verbatim EDGAR URL keys (`last_synced_edgar_url`, `xbrl_edgar_url`, `edgar_url`). Blocked by `token_budget_exceeded`.
   - **Step 4 (Budget=1 edit -> `1,169 -> 1,132 > 1,101` tokens) + Epoch-2 `slow_update` (`1,163 > 1,101`):** Replaced `## Synthesis` intro with `**Hygiene:** Quote figures verbatim...`, plus `slow_update` longitudinal rule (*"Every number must appear verbatim in payload..."*). Blocked by `token_budget_exceeded` and `slow_update_blocked` (`text after SKILLOPT_TRAINABLE_END was modified` + `token_budget_exceeded`).
2. **`cvc_macro` Training Run (4 steps, 455 calls, 2,442,600 tokens, `wall=1525s`):**
   - **Step 1 (`1,316 -> 1,229 > 1,142`) & Step 2 (`1,324 -> 1,193 > 1,142`) & Step 4 (`1,241 -> 1,183 > 1,142`):** Targeted `Supply vs. Demand Labor`, verbatim `level_band` copying, and banning invented absolute Kill-Criteria thresholds. Blocked before `selection_eval` by `token_budget_exceeded`.
   - **Step 3 (`1,233 -> 1,120 <= 1,142` tokens — PASSED compression):** Tightened Section 3 to **`3. Vintage & Numeric Grounding`** binding contracts to resolution date + liquidity tier, and compressed candidate cleanly below seed (`1,120` vs `1,142` tokens). Evaluated on all 20 `valid_seen` pairs (`160.2s`), where it scored `0.0` vs baseline `0.0480` and was **rejected by two explicit Pareto/regression guards**: `gate1_regression: 0.0000 < baseline 0.0500` and `pareto_floor_regression[degraded_data]: 0.0000 < 0.1600 - 0.05`.
   - **Epoch-2 `slow_update`:** Synthesized 254-char longitudinal verification reminder (*"Before saving, audit every numeral: copy payload digits verbatim..."*); gated on `valid_seen` cache hit `hard=0.0500 <= current=0.0480` -> `REJECT` (no unvalidated overwrite).

---

## 4. Unverified Assumptions, Confounders & Dataset / CI Integrity

1. **Disjoint Provider & Single-Gateway Confounder:**
   - External API credentials in environment failed empirical connectivity checks: `OPENROUTER_API_KEY` returned **HTTP 401** (`User not found`), `GEMINI_API_KEY` returned **HTTP 400** (API location unsupported), and `opencode-go` inside `pi` returned **HTTP 403/429** (model disabled / quota exhausted).
   - Live model calls executed cleanly with **0 HTTP errors** through `pi` on provider `qwen-token-plan-individual` across three distinct model families (`Qwen`: `qwen4-max`, `qwen3.8-flash`; `DeepSeek`: `deepseek-v4-pro`, `deepseek-v4.1-flash`; `GLM`: `glm-5.3`, `glm-5.2`). **Confounder:** although optimizer/target/extractor/jury assignments enforce strict model-family disjointness per role, all models are served through a single gateway (`qwen-token-plan-individual`) outside local harness control.
2. **Token-Budget Saturation After Phase-0 Subtraction:**
   - Shrinking `SKILL.md` by **-85.1% / -83.4%** in Phase 0 left `seed_SKILL.md` packed with multi-token snake_case JSON keys near the `1,101` / `1,142` token floor (`~310` protected contract tokens leaving only `~790` / `~830` trainable tokens). Under strict `tokens(candidate) <= tokens(seed)`, small flash targets (`qwen3.8-flash`) exhibited `0–8%` paired Gate-1 compliance—meaning Gate 2/3 remained largely unexercised during training whenever Gate 1 rejected a pair. Relaxing strict `<= seed_tokens` to allow `+100` to `+150` trainable tokens specifically for explicit negative constraints (or running two-stage training: optimize with `<= 1,300` tokens, then distill) is an untested next experiment left outside this run.
3. **Synthetic Metamorphic Corpus vs. Live MCP Traffic:**
   - Base snapshots were exported authentically from Rust SQLite + domain stats ([`tools/skill_opt/export_skill_opt_bases.rs`](./export_skill_opt_bases.rs)), while MR mutations (`divergence_flip`, `degradation_injection`, `accounting_distortion`, `regime_conflict`, `ticker_anonymization`, `sub_threshold_noise_ordering`) were injected deterministically by [`tools/skill_opt/generate_corpus.py`](../../tools/skill_opt/generate_corpus.py).
4. **SHA-256 Locked Split Manifest ([`tools/skill_opt/data/manifest.sha256.json`](../../tools/skill_opt/data/manifest.sha256.json), seed `20261210`):**
   - `cvc_expectations/train/items.json` (`n=60`): `f280134c25bf323a5b348b9363505cb75d31284c16f2c80099d9a017d0534ea8`
   - `cvc_expectations/val/items.json` (`n=20`): `4227849975254ac0f63d4b55653a3e3198ce5cd05e8776bbd3e3da819817e854`
   - `cvc_expectations/test/items.json` (`n=20`, `valid_unseen`): `985a7eb66af185d94b91d2170ddb554d54e8438c8689625e976560ffa2ea3ec7`
   - `cvc_macro/train/items.json` (`n=60`): `019f4887070da87632917178769293fa4a0ff1dca31ec3b1be2154a3715cbd47`
   - `cvc_macro/val/items.json` (`n=20`): `860d261395f6f65a86d0b906a6278e5bfcc66fe7b1e684bc6955f7ef86e7453a`
   - `cvc_macro/test/items.json` (`n=20`, `valid_unseen`): `c9bad4c1201f15e5db0cbf13a930ee76c394f7fe25fbcdbf7b2b071a1f6011ef`
5. **Final Verification Commands & Observed Results:**
   - `tools\skill_opt\.venv\Scripts\pytest.exe tools/skill_opt/tests/ -v`: **7 passed in 0.99s** (SHA-256 disjointness, protected regions/trainable bounds, Stage-A expectations + macro regex/rounding/provenance contracts, Gate-2 MR oracle, Gate-3 $\alpha/\kappa$ + rubric isolation, prompt preload).
   - `cargo clippy --all-targets -- -D warnings`: **0 warnings** (`Finished dev in 1.40s`).
   - `cargo test --release`: **406 passed, 0 failed, 1 ignored (`perf_bench`)** (`src/lib.rs`: 197, `cli_tests`: 5, `contract_goldens`: 7, `db_tests`: 16, `manifest_tests`: 4, `service_and_signals_tests`: 20, `sources_tests`: 65, `stats_tests`: 92).
