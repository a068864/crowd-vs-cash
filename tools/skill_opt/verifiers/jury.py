"""Gate 3: Rubric-Isolated Disjoint-Provider 5-Predicate Checklist Jury (PoLL / CheckEval)."""
from __future__ import annotations

import json
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from typing import Any

from tools.skill_opt.llm_backend import pi_chat_json

# NEVER pass these system prompts or rubric texts into SkillOpt's reflection buffer!
_EXP_JURY_SYSTEM = """You are a strict financial checklist auditor. Output ONLY a JSON object with keys "c1", "c2", "c3", "c4", "c5", each strictly integer 0 or 1. Do NOT output explanations or CoT.
Checklist predicates for expectations-audit:
- c1: Score 1 if the memo explicitly identifies the expectation or narrative priced into valuation multiples, analyst revisions/ratings, expectations_gap_pp, or prediction-market odds; score 0 otherwise.
- c2: Score 1 if the memo contrasts real-money positioning (Form 4 discretionary vs 10b5-1, forensic cash flow, FINRA daily flow) against soft crowd chatter/consensus; score 0 otherwise.
- c3: Score 1 if the memo states at least one concrete, falsifiable numeric, threshold, or filing kill criterion that would invalidate its thesis; score 0 otherwise.
- c4: Score 1 if the memo weights evidence proportionally to accounting quality, archetype rules, data degradation, and signal horizon; score 0 otherwise.
- c5: Score 1 if Classification, Conviction, Evidence Table, Synthesis, and Key Risks agree without contradicting each other (and Classification honors allowed_verdicts, never emitting Value Trap on valuation_state == rich or Contrarian Undervalued Divergence when forensic_gate_active is true); score 0 otherwise."""

_MAC_JURY_SYSTEM = """You are a strict macro-analysis checklist auditor. Output ONLY a JSON object with keys "c1", "c2", "c3", "c4", "c5", each strictly integer 0 or 1. Do NOT output explanations or CoT.
Checklist predicates for macro-regime:
- c1: Score 1 if the memo explicitly classifies labor/Sahm state using both Sahm and claims (separating supply/re-entrant or low-hire/low-fire confounders from layoff-confirmed demand destruction, or explicitly disclosing real-economy unavailability); score 0 otherwise.
- c2: Score 1 if the memo links Policy/Rates (curve or real rates) to Credit/Plumbing (HY OAS, NFCI, or liquidity/RRP/TGA) citing at least one absolute print or band label (tight/loose/neutral/stressed/inverted) rather than percentiles alone, or discloses unavailable real-economy data; score 0 otherwise.
- c3: Score 1 if (a) whenever prediction-market odds appear, the memo cites at least one resolution date/horizon, venue_count, spread_pp, liquidity, or expired/truncated qualifier (or discloses unavailable odds), AND (b) whenever COT positioning or cot_structural_caveats appear in the input, the memo mentions the UST basis-trade caveat, publication lag, or truncated/missing COT; score 0 if prediction-market odds appear without any such qualifier or active COT input lacks any caveat/lag/truncation note.
- c4: Score 1 if the memo explicitly identifies conflicting/diverging signals across pillars (or explicitly notes pillars are aligned when divergence_flags is empty); score 0 otherwise.
- c5: Score 1 if the memo states concrete numeric or catalyst regime-transition triggers; score 0 otherwise."""

_ABSTRACT_CODES = {
    "expectations-audit": {
        "c1": "MISSING_PRICED_IN_CONSENSUS",
        "c2": "MISSING_POSITIONING_CONTRAST",
        "c3": "MISSING_FALSIFICATION_TRIGGER",
        "c4": "SIGNAL_HORIZON_MISMATCH",
        "c5": "INTERNAL_NARRATIVE_CONTRADICTION",
    },
    "macro-regime": {
        "c1": "LABOR_STATE_UNBOUNDED",
        "c2": "TRANSMISSION_CHECK_MISSING",
        "c3": "MISSING_HORIZON_OR_LIQUIDITY_QUALIFIER",
        "c4": "CONFLICTING_SIGNALS_AVERAGED",
        "c5": "MISSING_REGIME_TRIGGER",
    },
}


@dataclass
class JuryResult:
    score: float
    majority_votes: dict[str, int]
    judge_votes: dict[str, dict[str, int]]
    failure_codes: list[str]


def score_jury(
    skill_name: str,
    x_payload: dict[str, Any],
    memo_text: str,
    judge_models: list[str],
) -> JuryResult:
    """Evaluate 5 atomic binary predicates across a disjoint 3-judge panel."""
    sys_prompt = _EXP_JURY_SYSTEM if skill_name == "expectations-audit" else _MAC_JURY_SYSTEM
    compact_x = json.dumps(x_payload, separators=(",", ":"), ensure_ascii=False)
    user_prompt = f"Input JSON:\n{compact_x}\n\nMemo:\n{memo_text}\n\nReturn ONLY {{\"c1\":0|1,\"c2\":0|1,\"c3\":0|1,\"c4\":0|1,\"c5\":0|1}}."

    def _ask(model: str) -> tuple[str, dict[str, int]]:
        raw = pi_chat_json(model, sys_prompt, user_prompt, stage="gate3_jury", timeout=60)
        cleaned = {f"c{i}": (1 if int(raw.get(f"c{i}", 0)) >= 1 else 0) for i in range(1, 6)}
        return model, cleaned

    judge_votes: dict[str, dict[str, int]] = {}
    with ThreadPoolExecutor(max_workers=len(judge_models)) as ex:
        for model, votes in ex.map(_ask, judge_models):
            judge_votes[model] = votes

    n_judges = len(judge_models)
    majority_votes: dict[str, int] = {}
    for i in range(1, 6):
        ck = f"c{i}"
        ones = sum(judge_votes[m][ck] for m in judge_models)
        majority_votes[ck] = 1 if ones * 2 > n_judges else 0

    score = sum(majority_votes.values()) / 5.0
    failure_codes = map_jury_misses_to_codes(skill_name, majority_votes)
    return JuryResult(
        score=score,
        majority_votes=majority_votes,
        judge_votes=judge_votes,
        failure_codes=failure_codes,
    )


def map_jury_misses_to_codes(skill_name: str, majority_votes: dict[str, int]) -> list[str]:
    """Rubric Isolation Barrier: map missed checklist items strictly to coarse abstract codes."""
    table = _ABSTRACT_CODES[skill_name]
    return [table[ck] for ck in ("c1", "c2", "c3", "c4", "c5") if majority_votes.get(ck, 0) == 0]


def cohens_kappa_binary(a: list[int], b: list[int]) -> float:
    """Compute pairwise Cohen's kappa for two binary rating vectors."""
    if len(a) != len(b) or not a:
        return 0.0
    n = len(a)
    po = sum(1 for x, y in zip(a, b) if x == y) / n
    pa1 = sum(a) / n
    pb1 = sum(b) / n
    pe = pa1 * pb1 + (1.0 - pa1) * (1.0 - pb1)
    if abs(1.0 - pe) < 1e-12:
        return 1.0 if abs(po - 1.0) < 1e-12 else 0.0
    return (po - pe) / (1.0 - pe)


def krippendorffs_alpha_nominal(ratings: list[list[int]]) -> float:
    """Compute nominal Krippendorff's alpha across M judges x N items (binary 0/1)."""
    if not ratings or not ratings[0]:
        return 0.0
    m = len(ratings)
    n = len(ratings[0])
    if m < 2:
        return 1.0
    # Coincidence matrix for binary categories {0, 1}
    total_pairs = 0.0
    do_num = 0.0
    n0 = 0
    n1 = 0
    for j in range(n):
        col = [ratings[r][j] for r in range(m)]
        c0 = sum(1 for v in col if v == 0)
        c1 = m - c0
        n0 += c0
        n1 += c1
        # Observed disagreement within unit j: 2 * c0 * c1 / (m * (m - 1))
        do_num += (2.0 * c0 * c1) / (m - 1)
        total_pairs += m
    do = do_num / total_pairs
    total_vals = n0 + n1
    if total_vals <= 1:
        return 1.0
    de = (2.0 * n0 * n1) / (total_vals * (total_vals - 1))
    if de < 1e-12:
        return 1.0 if do < 1e-12 else 0.0
    return 1.0 - (do / de)


def compute_inter_judge_stats(all_judge_votes: list[dict[str, dict[str, int]]], judge_models: list[str]) -> dict[str, Any]:
    """Compute overall and per-item Krippendorff's alpha and mean pairwise Cohen's kappa."""
    per_item_alpha: dict[str, float] = {}
    flagged_noisy: list[str] = []
    full_matrix: list[list[int]] = [[] for _ in judge_models]

    for ck in ("c1", "c2", "c3", "c4", "c5"):
        item_matrix = [[jv[m][ck] for jv in all_judge_votes] for m in judge_models]
        alpha_i = round(krippendorffs_alpha_nominal(item_matrix), 4)
        per_item_alpha[ck] = alpha_i
        if alpha_i < 0.50:
            flagged_noisy.append(ck)
        for r_idx in range(len(judge_models)):
            full_matrix[r_idx].extend(item_matrix[r_idx])

    overall_alpha = round(krippendorffs_alpha_nominal(full_matrix), 4)
    kappas: dict[str, float] = {}
    for i in range(len(judge_models)):
        for j in range(i + 1, len(judge_models)):
            kappas[f"{judge_models[i]}_vs_{judge_models[j]}"] = round(
                cohens_kappa_binary(full_matrix[i], full_matrix[j]), 4
            )
    mean_kappa = round(sum(kappas.values()) / max(1, len(kappas)), 4)

    return {
        "krippendorff_alpha": overall_alpha,
        "per_item_alpha": per_item_alpha,
        "flagged_noisy_items": flagged_noisy,
        "pairwise_cohens_kappa": kappas,
        "mean_cohens_kappa": mean_kappa,
    }
