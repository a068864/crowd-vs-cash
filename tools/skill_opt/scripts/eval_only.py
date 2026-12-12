"""Untouched holdout / selection evaluation script for crowd-vs-cash skills."""
from __future__ import annotations

import os

os.environ["PYTHONUTF8"] = "1"

import argparse
import json
import pathlib
import sys
from collections import defaultdict

REPO_ROOT = pathlib.Path(__file__).resolve().parents[3]
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from skillopt.config import flatten_config, load_config
from skillopt.utils import compute_score

from tools.skill_opt.envs.cvc_expectations.adapter import CvcExpectationsAdapter
from tools.skill_opt.envs.cvc_macro.adapter import CvcMacroAdapter
from tools.skill_opt.llm_backend import get_pi_token_summary, install_skillopt_pi_bridge, reset_pi_token_summary
from tools.skill_opt.tokenizer import count_tokens
from tools.skill_opt.verifiers.jury import compute_inter_judge_stats


def main() -> None:
    parser = argparse.ArgumentParser(description="Evaluate a skill on valid_seen or valid_unseen.")
    parser.add_argument("--config", required=True)
    parser.add_argument("--skill", required=True)
    parser.add_argument("--split", default="valid_unseen", choices=["valid_seen", "valid_unseen", "train"])
    parser.add_argument("--target-model", default="")
    parser.add_argument("--extractor-model", default="")
    parser.add_argument("--judge-models", nargs="+", default=[])
    parser.add_argument("--out-dir", default="")
    parser.add_argument("--limit", type=int, default=0)
    parser.add_argument("--workers", type=int, default=0)
    parser.add_argument("--temperature", type=float, default=0.0)
    args = parser.parse_args()

    cfg = load_config(args.config)
    flat = flatten_config(cfg)
    target_model = args.target_model or flat["target_model"]
    extractor_model = args.extractor_model or str(flat.get("extractor_model", "deepseek-v4.1-flash"))
    judge_models = list(args.judge_models) if args.judge_models else list(
        flat.get("judge_models", ["deepseek-v4-pro", "deepseek-v4.1-flash", "glm-5.3"])
    )

    install_skillopt_pi_bridge(flat["optimizer_model"], target_model)
    reset_pi_token_summary()

    allow_unseen = args.split in {"valid_unseen", "test"}
    env_name = flat["env"]
    common_kw = {
        "split_dir": str(REPO_ROOT / flat["split_dir"]),
        "split_mode": "split_dir",
        "workers": int(args.workers or flat.get("workers", 6)),
        "allow_unseen": allow_unseen,
        "limit": args.limit,
        "extractor_model": extractor_model,
        "judge_models": judge_models,
        "median_tokens_y_seed": float(flat.get("median_tokens_y_seed", 650.0)),
        "eval_temperature": float(args.temperature),
    }
    adapter = CvcExpectationsAdapter(**common_kw) if env_name == "cvc_expectations" else CvcMacroAdapter(**common_kw)
    adapter.setup(flat)
    adapter.extractor_model = extractor_model
    adapter.judge_models = judge_models

    skill_path = pathlib.Path(args.skill)
    if not skill_path.is_absolute():
        skill_path = REPO_ROOT / skill_path
    skill_text = skill_path.read_text(encoding="utf-8")

    out_dir = args.out_dir or str(
        REPO_ROOT / "tools" / "skill_opt" / "outputs" / f"eval_{env_name}_{args.split}_{target_model}_{skill_path.stem}"
    )
    os.makedirs(out_dir, exist_ok=True)

    env_mgr = adapter.build_eval_env(env_num=args.limit or 100, split=args.split, seed=int(flat.get("seed", 42)))
    results = adapter.rollout(env_mgr, skill_text, out_dir)
    hard, soft = compute_score(results)

    by_mr_class: dict[str, list[float]] = defaultdict(list)
    by_mr_type: dict[str, list[float]] = defaultdict(list)
    by_stratum: dict[str, list[dict]] = defaultdict(list)
    all_votes: list[dict[str, dict[str, int]]] = []
    for r in results:
        by_stratum[r["stratum"]].append(r)
        if r["gate1_pass"]:
            by_mr_class[r["mr_class"]].append(float(r["s_mr"]))
            by_mr_type[r["mr_type"]].append(float(r["s_mr"]))
            if r.get("jury_base_votes"):
                all_votes.append(r["jury_base_votes"])
            if r.get("jury_mutated_votes"):
                all_votes.append(r["jury_mutated_votes"])
        else:
            by_mr_class[r["mr_class"]].append(0.0)
            by_mr_type[r["mr_type"]].append(0.0)

    inter_judge = compute_inter_judge_stats(all_votes, judge_models) if all_votes else {}
    report = {
        "env": env_name,
        "split": args.split,
        "target_model": target_model,
        "extractor_model": extractor_model,
        "judge_models": judge_models,
        "temperature": float(args.temperature),
        "skill_path": str(skill_path),
        "skill_tokens": count_tokens(skill_text),
        "skill_bytes": len(skill_text.encode("utf-8")),
        "n_episodes": len(results),
        "gate1_pass_rate": round(sum(1 for r in results if r["gate1_pass"]) / max(1, len(results)), 4),
        "mean_soft": round(soft, 4),
        "mean_hard": round(hard, 4),
        "mean_s_jury": round(sum(r["s_jury"] for r in results) / max(1, len(results)), 4),
        "mr_class_rates": {k: round(sum(v) / len(v), 4) for k, v in sorted(by_mr_class.items())},
        "mr_type_rates": {k: round(sum(v) / len(v), 4) for k, v in sorted(by_mr_type.items())},
        "per_stratum": {
            k: {
                "n": len(rows),
                "gate1_pass_rate": round(sum(1 for r in rows if r["gate1_pass"]) / len(rows), 4),
                "mean_soft": round(sum(r["soft"] for r in rows) / len(rows), 4),
                "mean_s_mr": round(sum(r["s_mr"] if r["gate1_pass"] else 0.0 for r in rows) / len(rows), 4),
                "mean_s_jury": round(sum(r["s_jury"] for r in rows) / len(rows), 4),
            }
            for k, rows in sorted(by_stratum.items())
        },
        "inter_judge": inter_judge,
        "token_usage": get_pi_token_summary(),
        "results": results,
    }
    out_json = os.path.join(out_dir, "eval_report.json")
    with open(out_json, "w", encoding="utf-8") as f:
        json.dump(report, f, indent=2, ensure_ascii=False)
    print(json.dumps({k: v for k, v in report.items() if k != "results"}, indent=2))


if __name__ == "__main__":
    main()
