"""Offline zero-token re-scorer for cached SkillOpt rollout artifacts."""
from __future__ import annotations

import json
import pathlib
import sys
from collections import Counter

REPO_ROOT = pathlib.Path(__file__).resolve().parents[3]
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from tools.skill_opt.verifiers.metamorphic import score_metamorphic_pair
from tools.skill_opt.verifiers.stage_a import check_stage_a

DATA_DIR = REPO_ROOT / "tools" / "skill_opt" / "data"
REM_DIR = REPO_ROOT / "tools" / "skill_opt" / "outputs" / "remediation_v2"


def _load_episodes(bench: str, split: str) -> dict[str, dict]:
    items = json.loads((DATA_DIR / bench / split / "items.json").read_text(encoding="utf-8"))
    return {str(it["id"]): it for it in items}


def _extract_memos(conv_path: pathlib.Path) -> tuple[str, str]:
    conv = json.loads(conv_path.read_text(encoding="utf-8"))
    blob = conv[2]["content"]
    if "=== MEMO_MUTATED ===" in blob:
        b, m = blob.split("=== MEMO_MUTATED ===", 1)
        return b.replace("=== MEMO_BASE ===", "").strip(), m.strip()
    return blob, ""


def rescore_dir(label: str, bench: str, split: str, pred_dir: pathlib.Path) -> dict:
    eps = _load_episodes(bench, split)
    old_g1_pairs = 0
    old_g1_memos = 0
    new_g1_pairs = 0
    new_g1_memos = 0
    old_mr_shift_ok = 0
    old_mr_shift_tot = 0
    new_mr_shift_ok = 0
    old_mr_inv_ok = 0
    old_mr_inv_tot = 0
    new_mr_inv_ok = 0
    remaining_g1 = Counter()
    remaining_g1_examples: list[tuple[str, list[str]]] = []
    n_pairs = 0

    for ep_dir in sorted(pred_dir.iterdir()):
        res_p = ep_dir / "result.json"
        conv_p = ep_dir / "conversation.json"
        if not res_p.exists() or not conv_p.exists():
            continue
        r = json.loads(res_p.read_text(encoding="utf-8"))
        ep = eps[str(r["id"])]
        yb, ym = _extract_memos(conv_p)
        n_pairs += 1

        # Old Gate-1
        ob_v = r.get("gate1_base_violations") or []
        om_v = r.get("gate1_mutated_violations") or []
        old_g1_memos += (0 if ob_v else 1) + (0 if om_v else 1)
        if r.get("gate1_pass"):
            old_g1_pairs += 1

        # New Gate-1
        gb = check_stage_a(ep["skill"], ep["x_base"], yb)
        gm = check_stage_a(ep["skill"], ep["x_mutated"], ym)
        new_g1_memos += (1 if gb.passed else 0) + (1 if gm.passed else 0)
        if gb.passed and gm.passed:
            new_g1_pairs += 1
        else:
            for v in gb.violations + gm.violations:
                remaining_g1[v[:80]] += 1
            if len(remaining_g1_examples) < 10:
                remaining_g1_examples.append((f"{r['id']}", gb.violations + gm.violations))

        # Gate-2 MR (only where claims were cached)
        is_shift = ep["mr_class"] == "MR-Shift"
        if is_shift:
            old_mr_shift_tot += 1
        else:
            old_mr_inv_tot += 1
        if r.get("gate1_pass"):
            if is_shift:
                old_mr_shift_ok += 1 if r.get("s_mr", 0.0) >= 1.0 else 0
            else:
                old_mr_inv_ok += 1 if r.get("s_mr", 0.0) >= 1.0 else 0
        cb = r.get("claims_base") or {}
        cm = r.get("claims_mutated") or {}
        if cb and cm:
            mr_new = score_metamorphic_pair(ep, cb, cm)
            if gb.passed and gm.passed:
                if is_shift:
                    new_mr_shift_ok += 1 if mr_new.passed else 0
                else:
                    new_mr_inv_ok += 1 if mr_new.passed else 0

    return {
        "label": label,
        "n_pairs": n_pairs,
        "old_g1_pair_pct": round(100.0 * old_g1_pairs / max(1, n_pairs), 2),
        "old_g1_memos": f"{old_g1_memos}/{2 * n_pairs}",
        "new_g1_pair_pct": round(100.0 * new_g1_pairs / max(1, n_pairs), 2),
        "new_g1_memos": f"{new_g1_memos}/{2 * n_pairs}",
        "old_mr_shift_pct": round(100.0 * old_mr_shift_ok / max(1, old_mr_shift_tot), 2),
        "new_mr_shift_pct": round(100.0 * new_mr_shift_ok / max(1, old_mr_shift_tot), 2),
        "old_mr_inv_pct": round(100.0 * old_mr_inv_ok / max(1, old_mr_inv_tot), 2),
        "new_mr_inv_pct": round(100.0 * new_mr_inv_ok / max(1, old_mr_inv_tot), 2),
        "top_remaining_g1": remaining_g1.most_common(12),
        "examples": remaining_g1_examples,
    }


def main() -> None:
    targets = [
        ("valid_seen exp (ds4.1-flash)", "cvc_expectations", "val", REM_DIR / "cvc_expectations" / "selection_eval_baseline" / "predictions"),
        ("valid_seen mac (ds4.1-flash)", "cvc_macro", "val", REM_DIR / "cvc_macro" / "selection_eval_baseline" / "predictions"),
        ("holdout exp (qwen4-max)", "cvc_expectations", "test", REM_DIR / "holdout" / "cvc_expectations_qwen4max" / "predictions"),
        ("holdout exp (deepseek-v4-pro)", "cvc_expectations", "test", REM_DIR / "holdout" / "cvc_expectations_ds4pro" / "predictions"),
        ("holdout mac (qwen4-max)", "cvc_macro", "test", REM_DIR / "holdout" / "cvc_macro_qwen4max" / "predictions"),
        ("holdout mac (deepseek-v4-pro)", "cvc_macro", "test", REM_DIR / "holdout" / "cvc_macro_ds4pro" / "predictions"),
    ]
    rows = [rescore_dir(lbl, bench, sp, p) for lbl, bench, sp, p in targets if p.exists()]
    print(json.dumps(rows, indent=2))


if __name__ == "__main__":
    main()
