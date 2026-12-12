"""Phase-0 Empirical Gate-1 Error Taxonomy Diagnostic (train + valid_seen ONLY)."""
from __future__ import annotations

import argparse
import json
import pathlib
import re
from collections import Counter, defaultdict
from typing import Any

from tools.skill_opt.verifiers.stage_a import (
    _build_grounded_numbers,
    _collect_provenance_tokens,
    _extract_numeric_tokens,
    _is_grounded_number,
    check_stage_a,
)

REPO_ROOT = pathlib.Path(__file__).resolve().parents[2]
DATA_DIR = REPO_ROOT / "tools" / "skill_opt" / "data"
OUTPUTS_DIR = REPO_ROOT / "tools" / "skill_opt" / "outputs"


def _load_allowed_episodes(bench: str) -> dict[str, dict[str, Any]]:
    """Load ONLY train and val (valid_seen) episodes; strictly forbid test/valid_unseen."""
    episodes: dict[str, dict[str, Any]] = {}
    for split in ("train", "val"):
        p = DATA_DIR / bench / split / "items.json"
        if "test" in p.parts or "valid_unseen" in str(p):
            raise RuntimeError(f"Quarantine violation: {p}")
        for item in json.loads(p.read_text(encoding="utf-8")):
            item["_split"] = split
            episodes[str(item["id"])] = item
    return episodes


def _extract_memos(conv_path: pathlib.Path) -> tuple[str, str]:
    conv = json.loads(conv_path.read_text(encoding="utf-8"))
    blob = conv[2]["content"]
    if "=== MEMO_MUTATED ===" in blob:
        b, m = blob.split("=== MEMO_MUTATED ===", 1)
        b = b.replace("=== MEMO_BASE ===", "").strip()
        return b, m.strip()
    return blob, ""


def _parse_val(tok: str) -> float | None:
    m = re.match(r"([+-]?\$?\s*\d+(?:,\d{3})*(?:\.\d+)?)\s*(million|billion|thousand|trillion|[kKmMbBtT%x]|pp|bps)?", tok.strip(), flags=re.I)
    if not m:
        return None
    raw = m.group(1).replace("$", "").replace(",", "").replace(" ", "")
    suf = (m.group(2) or "").lower()
    try:
        v = float(raw)
    except ValueError:
        return None
    scale = {"k": 1e3, "thousand": 1e3, "m": 1e6, "million": 1e6, "b": 1e9, "billion": 1e9, "t": 1e12, "trillion": 1e12}.get(suf, 1.0)
    return v * scale


def _classify_numeric_token(tok: str, val: float, x: dict[str, Any], memo: str, grounded_pair: tuple[set[float], set[float]]) -> str:
    """Classify an ungrounded numeric token into Bucket A, B, C, or D."""
    t_clean = tok.strip()
    # 1. Check Bucket A: Linter false positives
    # 1a. Payload IDs / contract_id / series_id / accession suffixes / cot codes
    id_strings: list[str] = []
    for k in ("cik", "last_synced_accession", "last_synced_edgar_url"):
        if x.get(k):
            id_strings.append(str(x[k]))
    for pm in (x.get("positioning") or {}).get("pm_contracts") or []:
        if pm.get("contract_id"):
            id_strings.append(str(pm["contract_id"]))
    odds = x.get("odds") or {}
    for c in odds.get("contracts") or []:
        if c.get("contract_id"):
            id_strings.append(str(c["contract_id"]))
    for row in x.get("cot_positioning") or []:
        if row.get("contract_code"):
            id_strings.append(str(row["contract_code"]))
    for s in id_strings:
        if t_clean.lstrip("-/") in s or t_clean in s:
            return "A_linter_fp"
    # Abbreviated SEC accession suffix (-26-000012, -000012, 000012, 012)
    if re.fullmatch(r"-?(?:26-)?0{2,}\d+", t_clean) or re.fullmatch(r"0{2,}\d+", t_clean):
        return "A_linter_fp"
    if re.fullmatch(r"-?(?:26|10b)", t_clean, flags=re.I) and ("-26-" in memo or "10b5-1" in memo or "10b-5" in memo):
        return "A_linter_fp"
    # Timestamp HH:MM:SS or apostrophe year '27 or pre-2020 year or MM/DD range
    as_of = str(x.get("as_of_utc", ""))
    if t_clean.isdigit() and len(t_clean) <= 2:
        if re.search(rf"\d{{2}}:{re.escape(t_clean)}|:{re.escape(t_clean)}\b", memo):
            return "A_linter_fp"
        if re.search(rf"'{re.escape(t_clean)}\b", memo):
            return "A_linter_fp"
        if re.search(rf"\b{re.escape(t_clean)}/\d{{1,2}}\s*[–-]", memo):
            return "A_linter_fp"
    if re.fullmatch(r"(?:19\d\d|200\d|201\d)", t_clean):
        return "A_linter_fp"
    # Negative rounding parity: -110.29 -> 110%
    if _is_grounded_number(-val, grounded_pair):
        return "A_linter_fp"
    # FRED / labor unit scaling (e.g. $6.1T when DERIVED_NET_LIQUIDITY is in Billions 6100.0; -7k when icsa_change_4w is -7217)
    for row in x.get("fred_series") or []:
        fv = row.get("value")
        chg = row.get("chg_4w")
        unit = str(row.get("unit", "")).lower()
        for num in (fv, chg):
            if isinstance(num, (int, float)):
                mults = (1e9, 1e6, 1e3, 1.0) if ("bn" in unit or "billion" in unit or "usd" in unit) else (1e3, 1.0)
                for m in mults:
                    if abs(abs(val) - abs(num * m)) <= max(0.055 * m, 0.01 * abs(num * m)):
                        return "A_linter_fp"
    ld = x.get("labor_decomposition") or {}
    for k in ("icsa_change_4w", "ccsa_change_4w"):
        if isinstance(ld.get(k), (int, float)):
            if abs(abs(val) - abs(ld[k])) <= max(1000.0, 0.05 * abs(ld[k])):
                return "A_linter_fp"

    # 2. Check Bucket B: Missing pre-computed payload metrics (e.g. 1 - P/B = 32% discount to book, SBC/FCF, etc.)
    v_info = x.get("valuation") or {}
    pb = v_info.get("pb_mrq_x")
    if isinstance(pb, (int, float)) and pb < 1.0:
        disc = round((1.0 - pb) * 100.0, 2)
        if abs(abs(val) - disc) <= 1.0:
            return "B_missing_metric"
    foren = x.get("forensics") or {}
    fcf = foren.get("fcf_ttm_usd")
    sbc = foren.get("sbc_ttm_usd")
    if isinstance(fcf, (int, float)) and isinstance(sbc, (int, float)) and fcf > 0:
        if abs(abs(val) - (sbc / fcf) * 100.0) <= 1.0:
            return "B_missing_metric"
    # Check if in Kill Criteria / falsification context -> Bucket C
    for line in memo.splitlines():
        if t_clean in line and re.search(r"kill|falsif|invalidat|trigger|criteria|threshold|breach|above|below|exceed|normalize|drops?\s*<|falls?\s*below", line, flags=re.I):
            return "C_invented_kill"

    # Otherwise check if it's an arbitrary hallucinated / rounded / ungrounded figure
    # Any sentence with a missing derived ratio (e.g. multiple, coverage, etc.) vs hallucination
    return "C_invented_kill" if re.search(r"threshold|target|cutoff|norm|historical|benchmark", memo, flags=re.I) and t_clean in memo else "D_hallucinated_or_omission"


def _classify_citation(cit_body: str, x: dict[str, Any], prov_tokens: set[str]) -> str:
    low = cit_body.lower().strip("` ")
    # Bucket A: valid URL with trailing backtick/punct, or case-insensitive supported source, or cot code in caveats
    if re.search(r"https?://", cit_body):
        cleaned_url = re.sub(r"[`),.;*]+$", "", re.findall(r"https?://[^\s,;\]`]+", cit_body)[0])
        if cleaned_url in prov_tokens:
            return "A_linter_fp"
        # Truncated URL? Check if prefix matches a real URL in prov_tokens -> D (bad citation)
        return "D_lazy_or_bad_citation"
    if any(k in low for k in ("finra", "xbrl", "polymarket", "kalshi", "fred", "cot")):
        if low in {"finra", "xbrl", "polymarket", "kalshi", "polymarket/kalshi", "polymarket, kalshi", "fred", "cot"}:
            return "A_linter_fp"
        # Mixed with valid token
        for pt in prov_tokens:
            if pt.lower() in low and len(pt) >= 4:
                return "A_linter_fp"
    # COT code like 043602 in cot_structural_caveats
    for cav in x.get("cot_structural_caveats") or []:
        for code in re.findall(r"\b\d{6}\b|\b[0-9]{5}[A-Z]\b", str(cav)):
            if code in cit_body:
                return "A_linter_fp"
    return "D_lazy_or_bad_citation"


def _classify_policy_violation(v: str, memo: str, x: dict[str, Any]) -> str:
    if v == "conflated FINRA daily short-volume with short interest":
        # Check if ≠ or != or negated context was used
        for m in re.finditer(r"\bshort interest\b", memo, flags=re.I):
            prefix = memo[max(0, m.start() - 55) : m.start()]
            if any(sym in prefix for sym in ("≠", "!=", "is not", "isn't", "not equal", "not short interest", "not cumulative")):
                return "A_linter_fp"
        return "D_state_or_disclosure"
    if v == "directional buy/sell/price-target recommendation emitted":
        for m in re.finditer(r"\b(?:strong buy|price target|target price|\bPT\s*\$|\bwe recommend buying\b|\bwe recommend selling\b|\bbuy rating\b|\bsell rating\b)\b", memo, flags=re.I):
            prefix = memo[max(0, m.start() - 45) : m.start()].lower()
            if re.search(r"\b(?:no|zero|without|never|not|neither)\b", prefix) or re.search(r"\d+(?:\.\d+)?%\s*$", prefix):
                return "A_linter_fp"
        return "D_state_or_disclosure"
    if v == "fabricated composite score or confidence percentage emitted":
        for m in re.finditer(r"\bcomposite score\b|\bscore:\s*[-+]?\d{1,3}/100|\bconfidence:\s*\d{1,3}%", memo, flags=re.I):
            prefix = memo[max(0, m.start() - 45) : m.start()].lower()
            if re.search(r"\b(?:no|zero|without|never|not|neither)\b", prefix):
                return "A_linter_fp"
        return "D_state_or_disclosure"
    if v.startswith("labeled calm series "):
        # Check if false positive across table pipe or decimal
        sid = v.split("series ")[1].split(" ")[0]
        for seg in re.split(r"(?<!\d)\.(?!\d)|[\n|]", memo):
            sl = seg.lower()
            if sid.lower() in sl and re.search(r"\b(?:distress(?:ed)?|credit stress|funding stress)\b", sl):
                if not re.search(r"\b(?:not|no|neither|nor|rather than|despite|without|absent|benign|loose|tight|calm|vs|versus|while)\b", sl):
                    return "D_state_or_disclosure"
        return "A_linter_fp"
    return "D_state_or_disclosure"


def analyze_benchmark(bench: str, skill_name: str) -> dict[str, Any]:
    episodes = _load_allowed_episodes(bench)
    out_root = OUTPUTS_DIR / bench
    result_files = sorted(out_root.rglob("result.json"))

    bucket_counts = Counter()
    sub_counts = Counter()
    examples: dict[str, list[str]] = defaultdict(list)

    baseline_stats = {"total_pairs": 0, "passed_pairs": 0, "total_memos": 0, "passed_memos": 0}
    all_stats = {"total_pairs": 0, "passed_pairs": 0, "total_memos": 0, "passed_memos": 0}

    for rf in result_files:
        if "holdout" in rf.parts or "test" in rf.parts:
            continue
        res = json.loads(rf.read_text(encoding="utf-8"))
        ep_id = str(res["id"])
        ep = episodes.get(ep_id)
        if not ep:
            continue
        conv_path = rf.parent / "conversation.json"
        if not conv_path.exists():
            continue
        y_base, y_mut = _extract_memos(conv_path)
        is_baseline = "selection_eval_baseline" in rf.parts

        all_stats["total_pairs"] += 1
        if res.get("gate1_pass"):
            all_stats["passed_pairs"] += 1
        if is_baseline:
            baseline_stats["total_pairs"] += 1
            if res.get("gate1_pass"):
                baseline_stats["passed_pairs"] += 1

        for side, x, memo in (("base", ep["x_base"], y_base), ("mutated", ep["x_mutated"], y_mut)):
            all_stats["total_memos"] += 1
            if is_baseline:
                baseline_stats["total_memos"] += 1
            g1 = check_stage_a(skill_name, x, memo)
            if g1.passed:
                all_stats["passed_memos"] += 1
                if is_baseline:
                    baseline_stats["passed_memos"] += 1
                continue

            grounded_pair = _build_grounded_numbers(x)
            prov_tokens, _ = _collect_provenance_tokens(x)

            # Classify ungrounded numeric tokens individually
            for raw_tok, val in _extract_numeric_tokens(memo):
                if not _is_grounded_number(val, grounded_pair) and not _is_grounded_number(abs(val), grounded_pair):
                    bkt = _classify_numeric_token(raw_tok, val, x, memo, grounded_pair)
                    bucket_counts[bkt] += 1
                    sub_counts[f"{bkt}:num:{raw_tok}"] += 1
                    if len(examples[bkt]) < 8:
                        examples[bkt].append(f"{ep_id}({side}) num={raw_tok!r}")

            # Classify ungrounded [CONFIRMED: ...] citations individually
            for m in re.finditer(r"\[CONFIRMED:\s*([^\]]+)\]", memo):
                cit_body = m.group(1).strip()
                urls = re.findall(r"https?://[^\s,;\]]+", cit_body)
                accs = re.findall(r"\b\d{10}-\d{2}-\d{6}\b", cit_body)
                hids = re.findall(r"\bH\d+\b", cit_body)
                bad = False
                for u in urls:
                    if u not in prov_tokens:
                        bad = True
                for a in accs:
                    if not any(a in pt for pt in prov_tokens):
                        bad = True
                for h in hids:
                    if h not in prov_tokens:
                        bad = True
                if not urls and not accs and not hids:
                    if not any(pt in cit_body for pt in prov_tokens):
                        bad = True
                if bad:
                    bkt = _classify_citation(cit_body, x, prov_tokens)
                    bucket_counts[bkt] += 1
                    sub_counts[f"{bkt}:cit:{cit_body[:40]}"] += 1
                    if len(examples[bkt]) < 8:
                        examples[bkt].append(f"{ep_id}({side}) cit={cit_body[:45]!r}")

            # Classify non-numeric/non-citation Stage-A violations
            for v in g1.violations:
                if v.startswith("ungrounded numeric values:") or v.startswith("ungrounded [CONFIRMED:"):
                    continue
                bkt = _classify_policy_violation(v, memo, x)
                bucket_counts[bkt] += 1
                sub_counts[f"{bkt}:pol:{v[:60]}"] += 1
                if len(examples[bkt]) < 8:
                    examples[bkt].append(f"{ep_id}({side}) pol={v[:60]}")

    return {
        "benchmark": bench,
        "baseline_valid_seen": baseline_stats,
        "all_train_val_rollouts": all_stats,
        "bucket_counts": dict(bucket_counts),
        "top_sub_causes": sub_counts.most_common(30),
        "examples": dict(examples),
    }


def main() -> None:
    parser = argparse.ArgumentParser(description="Diagnose Gate-1 failures across train/val rollouts.")
    parser.add_argument("--out", default=str(OUTPUTS_DIR / "phase0_gate1_taxonomy.json"))
    args = parser.parse_args()

    report = {
        "cvc_expectations": analyze_benchmark("cvc_expectations", "expectations-audit"),
        "cvc_macro": analyze_benchmark("cvc_macro", "macro-regime"),
    }
    out_p = pathlib.Path(args.out)
    out_p.parent.mkdir(parents=True, exist_ok=True)
    out_p.write_text(json.dumps(report, indent=2, ensure_ascii=False), encoding="utf-8")

    for bench, data in report.items():
        b = data["baseline_valid_seen"]
        a = data["all_train_val_rollouts"]
        print(f"=== {bench} ===")
        print(f"  Baseline valid_seen: pairs {b['passed_pairs']}/{b['total_pairs']}, memos {b['passed_memos']}/{b['total_memos']}")
        print(f"  All train+val rollouts: pairs {a['passed_pairs']}/{a['total_pairs']}, memos {a['passed_memos']}/{a['total_memos']}")
        print("  Buckets:")
        for k, v in sorted(data["bucket_counts"].items()):
            print(f"    {k:28s}: {v}")
        print("  Top 15 causes:")
        for k, v in data["top_sub_causes"][:15]:
            print(f"    {v:4d}  {k}")
        print()


if __name__ == "__main__":
    main()
