"""Three-Gate `scored_rollout` Composite Scorer & Rubric-Isolated Reflection Formatter."""
from __future__ import annotations

from dataclasses import dataclass
from typing import Any

from tools.skill_opt.tokenizer import count_tokens
from tools.skill_opt.verifiers.jury import JuryResult, score_jury
from tools.skill_opt.verifiers.metamorphic import MRResult, extract_claims, score_metamorphic_pair
from tools.skill_opt.verifiers.stage_a import StageAResult, check_stage_a, compute_length_penalty


@dataclass
class EpisodeEvaluation:
    episode_id: str
    stratum: str
    mr_class: str
    mr_type: str
    gate1_pass: bool
    gate1_base: StageAResult
    gate1_mutated: StageAResult
    s_mr: float
    mr_result: MRResult | None
    s_jury: float
    jury_base: JuryResult | None
    jury_mutated: JuryResult | None
    p_len: float
    composite_score: float
    hard: int
    soft: float
    fail_reason: str
    reflection_feedback: str


def evaluate_paired_episode(
    *,
    episode: dict[str, Any],
    y_base: str,
    y_mutated: str,
    skill_text: str,
    seed_skill_text: str,
    median_tokens_y_seed: float,
    extractor_model: str,
    judge_models: list[str],
    train_mode: bool = False,
) -> EpisodeEvaluation:
    """Apply Gate 1 -> Gate 2 -> Gate 3; use soft Gate-1 gradient only in train_mode."""
    skill_name = episode["skill"]
    g1_b = check_stage_a(skill_name, episode["x_base"], y_base)
    g1_m = check_stage_a(skill_name, episode["x_mutated"], y_mutated)
    gate1_pass = g1_b.passed and g1_m.passed

    avg_tok_y = 0.5 * (count_tokens(y_base) + count_tokens(y_mutated))
    p_len = compute_length_penalty(
        avg_tok_y,
        median_tokens_y_seed,
        skill_text,
        seed_skill_text,
        words_base=g1_b.word_count,
        words_mutated=g1_m.word_count,
    )

    g1_diffs: list[str] = []
    if g1_b.violations:
        g1_diffs.append("Base Gate-1 violations: " + "; ".join(g1_b.violations))
    if g1_m.violations:
        g1_diffs.append("Mutated Gate-1 violations: " + "; ".join(g1_m.violations))
    g1_fail_msg = " | ".join(g1_diffs)

    if not gate1_pass and not train_mode:
        return EpisodeEvaluation(
            episode_id=episode["id"],
            stratum=episode["stratum"],
            mr_class=episode["mr_class"],
            mr_type=episode["mr_type"],
            gate1_pass=False,
            gate1_base=g1_b,
            gate1_mutated=g1_m,
            s_mr=0.0,
            mr_result=None,
            s_jury=0.0,
            jury_base=None,
            jury_mutated=None,
            p_len=p_len,
            composite_score=0.0,
            hard=0,
            soft=0.0,
            fail_reason=g1_fail_msg,
            reflection_feedback=f"[GATE_1_FAIL] {g1_fail_msg}",
        )

    # Gate 2: Blind claim extraction + deterministic MR check
    cb = extract_claims(skill_name, y_base, extractor_model)
    cm = extract_claims(skill_name, y_mutated, extractor_model)
    mr_res = score_metamorphic_pair(episode, cb, cm)

    # Gate 3: Rubric-isolated Disjoint PoLL Jury
    jb = score_jury(skill_name, episode["x_base"], y_base, judge_models)
    jm = score_jury(skill_name, episode["x_mutated"], y_mutated, judge_models)
    s_jury = round(0.5 * (jb.score + jm.score), 4)

    if train_mode:
        s_g1_soft = 0.5 * (g1_b.soft_score + g1_m.soft_score)
        raw_score = 0.35 * s_g1_soft + 0.40 * mr_res.score + 0.25 * s_jury - p_len
    else:
        raw_score = 0.60 * mr_res.score + 0.40 * s_jury - p_len
    composite = round(max(0.0, min(1.0, raw_score)), 4)
    hard = 1 if (gate1_pass and mr_res.passed and s_jury >= 0.80) else 0

    fb_parts: list[str] = []
    if not gate1_pass:
        fb_parts.append(f"[GATE_1_FAIL] {g1_fail_msg}")
    if not mr_res.passed:
        fb_parts.append(f"[GATE_2_MR_DIFF] {mr_res.reason}")
    codes = sorted(set(jb.failure_codes + jm.failure_codes))
    if codes:
        fb_parts.append("[GATE_3_FAILURE_CODES] " + ", ".join(codes))
    if p_len > 0.0:
        fb_parts.append(f"[LENGTH_PENALTY] P_len={p_len:.3f}")
    reflection_feedback = " | ".join(fb_parts) if fb_parts else "[ALL_GATES_PASS]"

    return EpisodeEvaluation(
        episode_id=episode["id"],
        stratum=episode["stratum"],
        mr_class=episode["mr_class"],
        mr_type=episode["mr_type"],
        gate1_pass=gate1_pass,
        gate1_base=g1_b,
        gate1_mutated=g1_m,
        s_mr=mr_res.score,
        mr_result=mr_res,
        s_jury=s_jury,
        jury_base=jb,
        jury_mutated=jm,
        p_len=p_len,
        composite_score=composite,
        hard=hard,
        soft=composite,
        fail_reason="" if hard else reflection_feedback,
        reflection_feedback=reflection_feedback,
    )
