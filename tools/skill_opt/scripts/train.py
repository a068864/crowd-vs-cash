"""SkillOpt training driver with Protected-Region, Slow-Update, and Per-Stratum Pareto-Floor safeguards."""
from __future__ import annotations

import os

os.environ["PYTHONUTF8"] = "1"

import argparse
import json
import pathlib
import sys

REPO_ROOT = pathlib.Path(__file__).resolve().parents[3]
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

import skillopt.engine.trainer as trainer_mod
import skillopt.model as skill_model_mod
import skillopt.optimizer.skill as skill_mod
import skillopt.optimizer.slow_update as slow_mod
import skillopt.prompts as prompts_mod
from skillopt.config import flatten_config, load_config
from skillopt.evaluation.gate import GateResult
from skillopt.utils import skill_hash

from tools.skill_opt.envs.cvc_expectations.adapter import CvcExpectationsAdapter
from tools.skill_opt.envs.cvc_macro.adapter import CvcMacroAdapter
from tools.skill_opt.llm_backend import install_skillopt_pi_bridge
from tools.skill_opt.tokenizer import count_tokens
from tools.skill_opt.verifiers.stage_a import (
    SKILL_DISTILL_TARGET_TOKENS,
    SKILL_MAX_TOKENS,
    SKILL_PENALTY_FREE_TOKENS,
    splice_trainable_region,
    split_trainable_region,
    validate_skill_contract,
)

_CONTRACT_PAIR = ("<!-- SKILLOPT_PROTECTED_START:contracts -->", "<!-- SKILLOPT_PROTECTED_END:contracts -->")
if _CONTRACT_PAIR not in skill_mod._PROTECTED_REGIONS:
    skill_mod._PROTECTED_REGIONS = (_CONTRACT_PAIR,) + skill_mod._PROTECTED_REGIONS


def preload_skillopt_prompts() -> list[str]:
    """Load local SkillOpt prompt templates into skillopt.prompts._cache."""
    prompt_dir = REPO_ROOT / "tools" / "skill_opt" / "prompts"
    loaded: list[str] = []
    for p in sorted(prompt_dir.glob("*.md")):
        cache_key = os.path.join(prompts_mod._PROMPTS_DIR, p.name)
        prompts_mod._cache[cache_key] = p.read_text(encoding="utf-8")
        loaded.append(p.stem)
    return loaded


def _build_adapter(flat_cfg: dict, *, allow_unseen: bool = False):
    env_name = flat_cfg["env"]
    common_kw = {
        "split_dir": str(REPO_ROOT / flat_cfg["split_dir"]),
        "split_mode": flat_cfg.get("split_mode", "split_dir"),
        "workers": int(flat_cfg.get("workers", 6)),
        "analyst_workers": int(flat_cfg.get("analyst_workers", 4)),
        "failure_only": bool(flat_cfg.get("failure_only", False)),
        "minibatch_size": int(flat_cfg.get("minibatch_size", 10)),
        "edit_budget": int(flat_cfg.get("edit_budget", 3)),
        "seed": int(flat_cfg.get("seed", 42)),
        "limit": int(flat_cfg.get("limit", 0) or 0),
        "allow_unseen": allow_unseen,
        "extractor_model": str(flat_cfg.get("extractor_model", "deepseek-v4.1-flash")),
        "judge_models": list(flat_cfg.get("judge_models", ["deepseek-v4-pro", "deepseek-v4.1-flash", "glm-5.3"])),
        "median_tokens_y_seed": float(flat_cfg.get("median_tokens_y_seed", 650.0)),
    }
    if env_name == "cvc_expectations":
        return CvcExpectationsAdapter(**common_kw)
    if env_name == "cvc_macro":
        return CvcMacroAdapter(**common_kw)
    raise ValueError(f"Unknown env: {env_name!r}")


def check_pareto_floor(
    best_strata: dict[str, float],
    cand_strata: dict[str, float],
    stratum_counts: dict[str, int] | None = None,
    *,
    cand_hard: float = 0.0,
    base_hard: float = 0.0,
) -> list[str]:
    """Check per-stratum Pareto floor using max(0.05, 1/n_stratum) when aggregate hard strictly improves."""
    reasons: list[str] = []
    improved_hard = cand_hard > base_hard + 1e-9
    counts = stratum_counts or {}
    for s_name, b_val in best_strata.items():
        if s_name not in cand_strata:
            continue
        n_s = int(counts.get(s_name, 0) or 0)
        tol = max(0.05, 1.0 / n_s) if (improved_hard and n_s > 0) else 0.05
        if float(cand_strata[s_name]) < float(b_val) - tol - 1e-9:
            reasons.append(
                f"pareto_floor_regression[{s_name}]: {cand_strata[s_name]:.4f} < {b_val:.4f} - {tol:.4f}"
            )
    return reasons


def main() -> None:
    parser = argparse.ArgumentParser(description="Train crowd-vs-cash skills with SkillOpt.")
    parser.add_argument("--config", required=True)
    parser.add_argument("--out_root", default="")
    parser.add_argument("--cfg-options", nargs="*", default=[])
    args = parser.parse_args()

    cfg = load_config(args.config, overrides=args.cfg_options)
    flat = flatten_config(cfg)
    if args.out_root:
        flat["out_root"] = args.out_root
    out_root = str(REPO_ROOT / flat["out_root"]) if not os.path.isabs(flat["out_root"]) else flat["out_root"]
    flat["out_root"] = out_root
    if not os.path.isabs(flat["skill_init"]):
        flat["skill_init"] = str(REPO_ROOT / flat["skill_init"])
    os.makedirs(out_root, exist_ok=True)
    preload_skillopt_prompts()

    flat["use_gate"] = True
    flat["slow_update_gate_with_selection"] = True

    install_skillopt_pi_bridge(flat["optimizer_model"], flat["target_model"])
    adapter = _build_adapter(flat, allow_unseen=False)
    adapter.setup(flat)
    seed_skill = pathlib.Path(flat["skill_init"]).read_text(encoding="utf-8")

    audit_log_path = os.path.join(out_root, "gate_audit.jsonl")
    state: dict = {
        "baseline_summary": None,
        "best_summary": None,
        "summary_by_hash": {},
        "last_apply_report": [],
    }

    orig_rollout = adapter.rollout
    orig_reflect = adapter.reflect
    orig_merge = trainer_mod.merge_patches
    orig_apply = trainer_mod.apply_patch_with_report
    orig_run_slow = trainer_mod.run_slow_update
    orig_replace_slow = trainer_mod.replace_slow_update_field
    orig_inject_slow = trainer_mod.inject_empty_slow_update_field
    orig_eval_gate = trainer_mod.evaluate_gate

    def _wrapped_rollout(env_manager, skill_content: str, out_dir: str, **kwargs):
        base_name = os.path.basename(out_dir)
        is_selection = base_name in {"selection_eval_baseline", "selection_eval", "final_selection_eval"} or "test" in base_name
        res = orig_rollout(env_manager, skill_content, out_dir, train_mode=(not is_selection), **kwargs)
        summary = dict(adapter.last_rollout_summary)
        sh = skill_hash(skill_content)
        if base_name in {"selection_eval_baseline", "selection_eval", "final_selection_eval"}:
            state["summary_by_hash"][sh] = summary
            if base_name == "selection_eval_baseline":
                state["baseline_summary"] = summary
                state["best_summary"] = summary
                if summary.get("median_y_tokens"):
                    adapter.median_tokens_y_seed = float(summary["median_y_tokens"])
        return res

    def _wrapped_reflect(rollout_results, skill_content: str, *r_args, **r_kwargs):
        _, inner, _ = split_trainable_region(skill_content)
        return orig_reflect(rollout_results, inner, *r_args, **r_kwargs)

    def _wrapped_merge(skill_content: str, failure_patches, success_patches, **m_kwargs):
        _, inner, _ = split_trainable_region(skill_content)
        return orig_merge(inner, failure_patches, success_patches, **m_kwargs)

    def _compress_trainable_block(candidate: str, target_tokens: int = SKILL_MAX_TOKENS) -> str:
        prefix, inner, suffix = split_trainable_region(candidate)
        _, seed_inner, _ = split_trainable_region(seed_skill)
        seed_words = max(50, len(seed_inner.split()))
        seed_chars = max(200, len(seed_inner))
        cur_cand = candidate
        sys_msg = (
            "Rewrite ONLY the trainable Markdown section of SKILL.md into ultra-dense telegraphic notation. "
            "Strip decorative `**` bolding, redundant backticks, and verbose parentheticals; use `;` and "
            "compact bullets to cut tokens aggressively while keeping EVERY newly added grounding/citation/FINRA/"
            "falsification rule, all required section headings, and archetype names. Return ONLY the inner Markdown "
            "text—no outer HTML comment markers and no code fences."
        )
        for pass_idx, (w_mult, c_mult) in enumerate(((0.95, 0.95), (0.82, 0.85), (0.70, 0.74)), 1):
            if count_tokens(cur_cand) <= target_tokens:
                return cur_cand
            _, cur_inner, _ = split_trainable_region(cur_cand)
            max_words = max(40, int(seed_words * w_mult))
            max_chars = max(160, int(seed_chars * c_mult))
            over_by = count_tokens(cur_cand) - target_tokens
            usr_msg = (
                f"Compression pass {pass_idx}: currently {over_by} tokens over target ({target_tokens}). "
                f"Cut strictly to save at least {over_by + 25} tokens, aiming for <= {max_words} words AND "
                f"<= {max_chars} chars:\n\n{cur_inner.strip()}"
            )
            try:
                resp, _ = skill_model_mod.chat_optimizer(
                    system=sys_msg, user=usr_msg, max_completion_tokens=4096, retries=2, stage="compress"
                )
                cleaned = resp.strip()
                if cleaned.startswith("```"):
                    cleaned = "\n".join(ln for ln in cleaned.splitlines() if not ln.strip().startswith("```")).strip()
                cur_cand = splice_trainable_region(prefix, cleaned, suffix)
            except Exception:
                break
        return cur_cand

    def _wrapped_apply(skill: str, patch):
        edits = patch.edits if hasattr(patch, "edits") else patch.get("edits", [])
        cur = skill
        reports = []
        for idx, edit in enumerate(edits, 1):
            prefix, inner, suffix = split_trainable_region(cur)
            cand_inner, rep = orig_apply(inner, {"edits": [edit]})
            cand = splice_trainable_region(prefix, cand_inner, suffix)
            row = rep[0] if rep else {"index": idx, "status": "unknown"}
            ok, errs = validate_skill_contract(adapter.skill_name, cand, seed_skill, enforce_token_cap=False)
            if ok:
                cur = cand
            else:
                row["status"] = "skipped_contract_guard"
                row["guard_errors"] = errs
            reports.append(row)

        if cur != skill and count_tokens(cur) > SKILL_MAX_TOKENS:
            compressed = _compress_trainable_block(cur, target_tokens=SKILL_MAX_TOKENS)
            ok_c, errs_c = validate_skill_contract(
                adapter.skill_name, compressed, seed_skill, enforce_token_cap=True, max_tokens=SKILL_MAX_TOKENS
            )
            reports.append(
                {
                    "index": len(reports) + 1,
                    "op": "auto_compress",
                    "status": "applied_compress" if ok_c else "compress_still_over_budget",
                    "tokens_before": count_tokens(cur),
                    "tokens_after": count_tokens(compressed),
                    "guard_errors": errs_c,
                }
            )
            cur = compressed

        ok_final, errs_final = validate_skill_contract(
            adapter.skill_name, cur, seed_skill, enforce_token_cap=True, max_tokens=SKILL_MAX_TOKENS
        )
        if not ok_final:
            with open(audit_log_path, "a", encoding="utf-8") as af:
                af.write(
                    json.dumps(
                        {
                            "event": "apply_blocked_over_budget",
                            "cand_tokens": count_tokens(cur),
                            "max_tokens": SKILL_MAX_TOKENS,
                            "errors": errs_final,
                            "reports": reports,
                        },
                        ensure_ascii=False,
                    )
                    + "\n"
                )
            state["last_apply_report"] = reports
            return skill, reports

        state["last_apply_report"] = reports
        return cur, reports

    def _wrapped_inject_slow(skill: str) -> str:
        # Keep seed_skill clean without growing past token budget at epoch 1 placeholder
        return skill

    def _wrapped_run_slow(skill_content: str, results_prev, results_curr, items, **s_kwargs):
        _, inner_curr, _ = split_trainable_region(skill_content)
        if s_kwargs.get("prev_skill"):
            _, s_kwargs["prev_skill"], _ = split_trainable_region(s_kwargs["prev_skill"])
        return orig_run_slow(inner_curr, results_prev, results_curr, items, **s_kwargs)

    def _wrapped_replace_slow(skill: str, new_content: str) -> str:
        prefix, inner, suffix = split_trainable_region(skill)
        cleaned_inner = slow_mod._strip_all_slow_update_fields(inner).strip()
        block = (
            f"\n\n{slow_mod.SLOW_UPDATE_START}\n"
            f"{new_content.strip()}\n"
            f"{slow_mod.SLOW_UPDATE_END}"
        )
        cand = splice_trainable_region(prefix, cleaned_inner + block, suffix)
        ok, errs = validate_skill_contract(
            adapter.skill_name, cand, seed_skill, enforce_token_cap=True, max_tokens=SKILL_MAX_TOKENS
        )
        if not ok:
            with open(audit_log_path, "a", encoding="utf-8") as af:
                af.write(json.dumps({"event": "slow_update_blocked", "cand_tokens": count_tokens(cand), "errors": errs}) + "\n")
            return skill
        return cand

    def _wrapped_eval_gate(
        candidate_skill: str,
        cand_hard: float,
        current_skill: str,
        current_score: float,
        best_skill: str,
        best_score: float,
        best_step: int,
        global_step: int,
        *,
        cand_soft: float = 0.0,
        metric: str = "hard",
        mixed_weight: float = 0.5,
    ):
        cand_h = skill_hash(candidate_skill)
        cand_sum = state["summary_by_hash"].get(cand_h) or dict(adapter.last_rollout_summary)
        base_sum = state["baseline_summary"] or {}
        best_sum = state["best_summary"] or base_sum

        pareto_block_reasons: list[str] = []
        ok_contract, contract_errs = validate_skill_contract(
            adapter.skill_name, candidate_skill, seed_skill, enforce_token_cap=True, max_tokens=SKILL_MAX_TOKENS
        )
        if not ok_contract:
            pareto_block_reasons.extend(contract_errs)

        base_g1 = float(base_sum.get("gate1_pass_rate", 0.0))
        cand_g1 = float(cand_sum.get("gate1_pass_rate", 0.0))
        if cand_g1 + 1e-9 < base_g1:
            pareto_block_reasons.append(f"gate1_regression: {cand_g1:.4f} < baseline {base_g1:.4f}")

        best_strata = best_sum.get("by_stratum_soft", {})
        cand_strata = cand_sum.get("by_stratum_soft", {})
        stratum_counts = best_sum.get("by_stratum_counts") or cand_sum.get("by_stratum_counts") or {}
        base_hard = float(base_sum.get("mean_hard", 0.0))
        pareto_block_reasons.extend(
            check_pareto_floor(
                best_strata,
                cand_strata,
                stratum_counts,
                cand_hard=float(cand_hard),
                base_hard=base_hard,
            )
        )

        if pareto_block_reasons:
            gate_res = GateResult(
                action="reject",
                current_skill=current_skill,
                current_score=current_score,
                best_skill=best_skill,
                best_score=best_score,
                best_step=best_step,
            )
        else:
            gate_res = orig_eval_gate(
                candidate_skill=candidate_skill,
                cand_hard=cand_hard,
                current_skill=current_skill,
                current_score=current_score,
                best_skill=best_skill,
                best_score=best_score,
                best_step=best_step,
                global_step=global_step,
                cand_soft=cand_soft,
                metric=metric,
                mixed_weight=mixed_weight,
            )
            if gate_res.action == "accept_new_best":
                state["best_summary"] = cand_sum

        audit_entry = {
            "step": global_step,
            "action": gate_res.action,
            "pareto_block_reasons": pareto_block_reasons,
            "cand_soft": cand_soft,
            "cand_hard": cand_hard,
            "best_score_after": gate_res.best_score,
            "cand_tokens": count_tokens(candidate_skill),
            "seed_tokens": count_tokens(seed_skill),
            "max_tokens": SKILL_MAX_TOKENS,
            "cand_summary": cand_sum,
            "apply_report": state["last_apply_report"],
        }
        with open(audit_log_path, "a", encoding="utf-8") as af:
            af.write(json.dumps(audit_entry, ensure_ascii=False) + "\n")
        return gate_res

    adapter.rollout = _wrapped_rollout  # type: ignore[method-assign]
    adapter.reflect = _wrapped_reflect  # type: ignore[method-assign]
    trainer_mod.merge_patches = _wrapped_merge
    trainer_mod.apply_patch_with_report = _wrapped_apply
    trainer_mod.run_slow_update = _wrapped_run_slow
    trainer_mod.inject_empty_slow_update_field = _wrapped_inject_slow
    trainer_mod.replace_slow_update_field = _wrapped_replace_slow
    trainer_mod.evaluate_gate = _wrapped_eval_gate

    trainer = trainer_mod.ReflACTTrainer(cfg=flat, adapter=adapter)
    summary = trainer.train()

    # Post-training lossless distillation pass toward <= 1,150 tokens if best_skill exceeds target
    best_path = pathlib.Path(out_root) / "best_skill.md"
    if best_path.exists():
        best_skill_txt = best_path.read_text(encoding="utf-8")
        best_toks = count_tokens(best_skill_txt)
        if best_toks > SKILL_DISTILL_TARGET_TOKENS and best_skill_txt != seed_skill:
            distilled = _compress_trainable_block(best_skill_txt, target_tokens=SKILL_DISTILL_TARGET_TOKENS)
            ok_d, errs_d = validate_skill_contract(
                adapter.skill_name, distilled, seed_skill, enforce_token_cap=True, max_tokens=SKILL_MAX_TOKENS
            )
            distill_rec: dict = {
                "event": "post_train_distill",
                "tokens_before": best_toks,
                "tokens_after": count_tokens(distilled),
                "contract_ok": ok_d,
                "contract_errors": errs_d,
                "accepted": False,
            }
            if ok_d and distilled != best_skill_txt and count_tokens(distilled) < best_toks:
                sel_env = adapter.build_eval_env(
                    env_num=int(flat.get("sel_env_num", 20)),
                    split="valid_seen",
                    seed=int(flat.get("seed", 42)),
                )
                dist_dir = os.path.join(out_root, "post_train_distill_eval")
                dist_results = orig_rollout(sel_env, distilled, dist_dir, train_mode=False)
                dist_sum = dict(adapter.last_rollout_summary)
                best_sum = state["best_summary"] or state["baseline_summary"] or {}
                d_hard = float(dist_sum.get("mean_hard", 0.0))
                b_hard = float(best_sum.get("mean_hard", 0.0))
                d_soft = float(dist_sum.get("mean_soft", 0.0))
                b_soft = float(best_sum.get("mean_soft", 0.0))
                d_g1 = float(dist_sum.get("gate1_pass_rate", 0.0))
                b_g1 = float(best_sum.get("gate1_pass_rate", 0.0))
                strata_ok = all(
                    float(dist_sum.get("by_stratum_soft", {}).get(k, 0.0)) >= float(v) - 1e-9
                    for k, v in (best_sum.get("by_stratum_soft") or {}).items()
                )
                distill_rec["distill_summary"] = dist_sum
                if d_hard + 1e-9 >= b_hard and d_soft + 1e-9 >= b_soft and d_g1 + 1e-9 >= b_g1 and strata_ok:
                    best_path.write_text(distilled, encoding="utf-8")
                    distill_rec["accepted"] = True
                    summary["post_train_distill"] = distill_rec
            with open(audit_log_path, "a", encoding="utf-8") as af:
                af.write(json.dumps(distill_rec, ensure_ascii=False) + "\n")

    with open(os.path.join(out_root, "train_summary.json"), "w", encoding="utf-8") as f:
        json.dump(summary, f, indent=2, ensure_ascii=False)
    print(f"\nTraining complete: {out_root}")


if __name__ == "__main__":
    main()
