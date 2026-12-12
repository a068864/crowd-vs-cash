"""Aggregate valid_unseen holdout reports, paired binomial sign tests, and promotion gate checks."""
from __future__ import annotations

import argparse
import json
import pathlib
import sys
from scipy.stats import binomtest

REPO_ROOT = pathlib.Path(__file__).resolve().parents[3]
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))


def _load_report(report_dir: pathlib.Path) -> dict:
    p = report_dir / "eval_report.json"
    if not p.exists():
        raise FileNotFoundError(f"Missing eval_report.json in {report_dir}")
    return json.loads(p.read_text(encoding="utf-8"))


def _paired_sign_test(seed_results: list[dict], best_results: list[dict]) -> dict:
    best_by_id = {str(r["id"]): r for r in best_results}
    wins = 0
    losses = 0
    ties = 0
    for sr in seed_results:
        eid = str(sr["id"])
        br = best_by_id.get(eid)
        if not br:
            continue
        sj = float(sr.get("s_jury", 0.0))
        bj = float(br.get("s_jury", 0.0))
        if bj > sj + 1e-9:
            wins += 1
        elif bj + 1e-9 < sj:
            losses += 1
        else:
            ties += 1
    n_non_tie = wins + losses
    p_val = float(binomtest(wins, n_non_tie, p=0.5, alternative="greater").pvalue) if n_non_tie > 0 else 1.0
    return {"wins": wins, "losses": losses, "ties": ties, "n_non_tie": n_non_tie, "p_value": round(p_val, 6)}


def _evaluate_pair(
    bench: str,
    target_label: str,
    seed_report: dict,
    best_report: dict,
    best_equals_seed: bool,
    cargo_passed: bool,
) -> dict:
    sign_res = _paired_sign_test(seed_report.get("results", []), best_report.get("results", []))
    inter = best_report.get("inter_judge") or {}
    alpha = inter.get("krippendorff_alpha")

    # 4 strict promotion assertions
    a1_gate1 = float(best_report.get("gate1_pass_rate", 0.0)) >= 1.0 - 1e-9 and cargo_passed
    a2_mr = True
    mr_regressions: list[str] = []
    for k, s_val in (seed_report.get("mr_class_rates") or {}).items():
        b_val = (best_report.get("mr_class_rates") or {}).get(k, 0.0)
        if b_val + 1e-9 < s_val:
            a2_mr = False
            mr_regressions.append(f"mr_class[{k}]: {b_val} < {s_val}")
    for s_name, s_row in (seed_report.get("per_stratum") or {}).items():
        b_row = (best_report.get("per_stratum") or {}).get(s_name, {})
        if float(b_row.get("mean_s_mr", 0.0)) + 1e-9 < float(s_row.get("mean_s_mr", 0.0)):
            a2_mr = False
            mr_regressions.append(f"stratum[{s_name}]: {b_row.get('mean_s_mr')} < {s_row.get('mean_s_mr')}")

    a3_jury = (
        (not best_equals_seed)
        and sign_res["p_value"] < 0.05
        and alpha is not None
        and float(alpha) >= 0.50
    )
    a4_tokens = int(best_report.get("skill_tokens", 0)) <= int(seed_report.get("skill_tokens", 0))

    failed_reasons: list[str] = []
    if not a1_gate1:
        failed_reasons.append(f"Assertion 1 failed: Gate-1={best_report.get('gate1_pass_rate')} (requires 1.0) / cargo={cargo_passed}")
    if not a2_mr:
        failed_reasons.append("Assertion 2 failed: MR regressions " + ", ".join(mr_regressions))
    if not a3_jury:
        failed_reasons.append(
            f"Assertion 3 failed: best_equals_seed={best_equals_seed}, sign_p={sign_res['p_value']} (req <0.05), alpha={alpha} (req >=0.50)"
        )
    if not a4_tokens:
        failed_reasons.append(f"Assertion 4 failed: tokens {best_report.get('skill_tokens')} > seed {seed_report.get('skill_tokens')}")

    return {
        "bench": bench,
        "target_model": target_label,
        "best_equals_seed": best_equals_seed,
        "seed": {
            "skill_tokens": seed_report.get("skill_tokens"),
            "gate1_pass_rate": seed_report.get("gate1_pass_rate"),
            "mean_soft": seed_report.get("mean_soft"),
            "mean_hard": seed_report.get("mean_hard"),
            "mean_s_jury": seed_report.get("mean_s_jury"),
            "mr_class_rates": seed_report.get("mr_class_rates"),
            "mr_type_rates": seed_report.get("mr_type_rates"),
            "per_stratum": seed_report.get("per_stratum"),
            "inter_judge": seed_report.get("inter_judge"),
        },
        "best": {
            "skill_tokens": best_report.get("skill_tokens"),
            "gate1_pass_rate": best_report.get("gate1_pass_rate"),
            "mean_soft": best_report.get("mean_soft"),
            "mean_hard": best_report.get("mean_hard"),
            "mean_s_jury": best_report.get("mean_s_jury"),
            "mr_class_rates": best_report.get("mr_class_rates"),
            "mr_type_rates": best_report.get("mr_type_rates"),
            "per_stratum": best_report.get("per_stratum"),
            "inter_judge": best_report.get("inter_judge"),
        },
        "paired_sign_test": sign_res,
        "assertions": {
            "a1_gate1_100pct_and_cargo": a1_gate1,
            "a2_mr_non_inferior_all_strata": a2_mr,
            "a3_jury_sign_p_lt_005_and_alpha_ge_050": a3_jury,
            "a4_tokens_le_seed": a4_tokens,
        },
        "promoted": len(failed_reasons) == 0,
        "failed_reasons": failed_reasons,
    }


def main() -> None:
    parser = argparse.ArgumentParser(description="Summarize valid_unseen holdout results.")
    parser.add_argument("--holdout-dir", default="tools/skill_opt/outputs/holdout")
    parser.add_argument("--outputs-dir", default="tools/skill_opt/outputs")
    parser.add_argument("--cargo-passed", action="store_true", default=True)
    parser.add_argument("--out", default="tools/skill_opt/outputs/holdout/holdout_summary.json")
    args = parser.parse_args()

    holdout_root = REPO_ROOT / args.holdout_dir
    out_root = REPO_ROOT / args.outputs_dir

    rows: list[dict] = []
    skill_promote: dict[str, bool] = {}

    for bench, seed_rel in (
        ("cvc_expectations", "tools/skill_opt/envs/cvc_expectations/skills/seed_SKILL.md"),
        ("cvc_macro", "tools/skill_opt/envs/cvc_macro/skills/seed_SKILL.md"),
    ):
        seed_txt = (REPO_ROOT / seed_rel).read_text(encoding="utf-8")
        best_path = out_root / bench / "best_skill.md"
        best_txt = best_path.read_text(encoding="utf-8") if best_path.exists() else seed_txt
        best_eq_seed = best_txt == seed_txt

        all_targets_pass = True
        for t_slug, t_model in (("qwen4max", "qwen4-max"), ("deepseekv4pro", "deepseek-v4-pro")):
            seed_dir = holdout_root / f"{bench}_{t_slug}_seed"
            if not seed_dir.exists():
                continue
            seed_rep = _load_report(seed_dir)
            best_dir = holdout_root / f"{bench}_{t_slug}_best"
            if (not best_eq_seed) and best_dir.exists():
                best_rep = _load_report(best_dir)
                pair_eq = False
            else:
                best_rep = seed_rep
                pair_eq = True
            ev = _evaluate_pair(bench, t_model, seed_rep, best_rep, pair_eq, args.cargo_passed)
            rows.append(ev)
            if not ev["promoted"]:
                all_targets_pass = False
        skill_promote[bench] = all_targets_pass and any(r["bench"] == bench for r in rows)

    summary = {"evaluations": rows, "promotion_verdict": skill_promote}
    out_path = REPO_ROOT / args.out
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(summary, indent=2, ensure_ascii=False), encoding="utf-8")
    print(json.dumps(summary, indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()
