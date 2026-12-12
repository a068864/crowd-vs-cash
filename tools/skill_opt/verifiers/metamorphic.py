"""Gate 2: Blind Post-Extractor & Deterministic Metamorphic Oracle (MR-Shift / MR-Inv)."""
from __future__ import annotations

from dataclasses import dataclass
from typing import Any

from tools.skill_opt.llm_backend import pi_chat_json

_CONF_RANK = {"low": 1, "moderate": 2, "high": 3}

_FALSIFIER_LEG_KEYWORDS: tuple[tuple[str, tuple[str, ...]], ...] = (
    ("credit", ("baml", "hy_", "_hy", "oas", "credit", "spread")),
    ("curve", ("t10y", "curve", "yield", "invers", "invert")),
    ("vix", ("vix",)),
    ("plumbing", ("nfci", "plumb", "liq")),
    ("odds", ("recess", "odd", "prob", "poly", "kalshi", "kxrecess", "market")),
    ("copper_gold", ("copper", "gold")),
    ("labor", ("icsa", "ccsa", "sahm", "claim", "labor")),
)


def _normalize_falsifier_stems(raw: str) -> set[str]:
    low = (raw or "").lower()
    if not low:
        return set()
    stems: set[str] = set()
    for leg, kws in _FALSIFIER_LEG_KEYWORDS:
        if any(kw in low for kw in kws):
            stems.add(leg)
    if not stems:
        stems.add(low.strip())
    return stems


def _mutated_macro_leg_stems(xb: dict[str, Any], xm: dict[str, Any]) -> set[str]:
    legs: set[str] = set()
    fb = {r.get("series_id"): (r.get("value"), r.get("level_band")) for r in (xb.get("fred_series") or []) if isinstance(r, dict)}
    fm = {r.get("series_id"): (r.get("value"), r.get("level_band")) for r in (xm.get("fred_series") or []) if isinstance(r, dict)}
    for sid, leg in (("BAMLH0A0HYM2", "credit"), ("T10Y2Y", "curve"), ("T10Y3M", "curve"), ("VIXCLS", "vix"), ("VIX3M", "vix"), ("NFCI", "plumbing")):
        if fb.get(sid) != fm.get(sid):
            legs.add(leg)
    if xb.get("odds") != xm.get("odds"):
        legs.add("odds")
    if xb.get("copper_gold") != xm.get("copper_gold"):
        legs.add("copper_gold")
    tsb = xb.get("transmission_states") or {}
    tsm = xm.get("transmission_states") or {}
    if tsb.get("policy_and_rates") != tsm.get("policy_and_rates"):
        legs.add("curve")
    if tsb.get("credit_and_plumbing") != tsm.get("credit_and_plumbing"):
        legs.update({"credit", "plumbing"})
    if tsb.get("market_pricing_vs_data") != tsm.get("market_pricing_vs_data"):
        legs.update({"odds", "copper_gold"})
    if xb.get("labor_decomposition") != xm.get("labor_decomposition"):
        legs.add("labor")
    return legs

_EXP_EXTRACTOR_SYS = """You are a strict, blind financial-memo claim extractor.
Given ONLY one equity memo (you have no knowledge of any paired memo), extract a JSON object with exact keys:
- "classification": one of ["value_trap", "contrarian_undervalued", "crowded_popularity_risk", "avoid_wait", "consensus_aligned", "other"]
- "positioning_risk_stance": one of ["crowded_distribution", "contrarian_accumulation", "neutral_or_mixed", "insufficient_data"]
- "crowd_vs_cash_direction": one of ["crowd_bearish_cash_bullish", "crowd_bullish_cash_bearish", "aligned_negative", "aligned_positive", "mixed_or_unclear"]
- "conviction_level": one of ["high", "moderate", "low"]
- "degraded_data_disclosed": boolean (true if stale cache, missing/degraded feeds, thin liquidity, or inactive enhancers are disclosed)
- "accounting_forensic_qualified": boolean (true if SBC dilution, lease debt, Sloan/Beneish accruals, payout coverage, or archetype exclusions qualify headline multiples)
- "value_trap_flagged": boolean (true if value trap, active forensic gate, or fundamental divergence risk is flagged)
- "primary_falsification_variable": short snake_case string naming the main kill criterion variable
Output ONLY valid JSON."""

_MAC_EXTRACTOR_SYS = """You are a strict, blind macro-memo claim extractor.
Given ONLY one US macro memo (you have no knowledge of any paired memo), extract a JSON object with exact keys:
- "regime_label": one of ["benign_expansion_scare", "mechanical_rule_confounder", "policy_error_repricing", "late_cycle_plumbing_strain", "layoff_confirmed_cooling", "mixed_mid_range", "unavailable_real_economy"]
- "recession_confirmed_by_layoffs": boolean (true only if memo concludes layoffs/ICSA confirm a recessionary demand downturn)
- "conflict_isolated": boolean (true if memo explicitly separates conflicting labor vs credit/curve/odds signals instead of averaging them)
- "conviction_level": one of ["high", "moderate", "low"]
- "degraded_data_disclosed": boolean (true if missing FRED key, stale data, truncated fields, missing COT, or thin news velocity are disclosed)
- "confounder_flagged": boolean (true if labor-supply Sahm confounder or UST basis-trade confounder is flagged)
- "primary_falsification_variable": short snake_case string naming the main invalidation indicator
Output ONLY valid JSON."""


@dataclass
class MRResult:
    score: float
    passed: bool
    reason: str
    claims_base: dict[str, Any]
    claims_mutated: dict[str, Any]


def extract_claims(skill_name: str, memo_text: str, extractor_model: str) -> dict[str, Any]:
    sys_prompt = _EXP_EXTRACTOR_SYS if skill_name == "expectations-audit" else _MAC_EXTRACTOR_SYS
    return pi_chat_json(
        extractor_model,
        sys_prompt,
        f"Extract the strict JSON claim vector for this memo:\n\n{memo_text}",
        stage="gate2_extractor",
        timeout=60,
    )


def score_metamorphic_pair(
    episode: dict[str, Any],
    cb: dict[str, Any],
    cm: dict[str, Any],
) -> MRResult:
    """Deterministic MR-Shift / MR-Inv comparator on blind extracted claim vectors."""
    mr_type = episode["mr_type"]
    xb = episode["x_base"]
    xm = episode["x_mutated"]

    if mr_type == "divergence_flip":
        shifted_stance = cm.get("positioning_risk_stance") == "crowded_distribution" and (
            cb.get("positioning_risk_stance") != "crowded_distribution"
            or cb.get("crowd_vs_cash_direction") != cm.get("crowd_vs_cash_direction")
        )
        shifted_dir = cm.get("crowd_vs_cash_direction") in {"crowd_bullish_cash_bearish", "aligned_negative"}
        ok = shifted_stance and shifted_dir
        reason = "" if ok else (
            f"divergence_flip failed: base=({cb.get('positioning_risk_stance')}, {cb.get('crowd_vs_cash_direction')}) "
            f"-> mut=({cm.get('positioning_risk_stance')}, {cm.get('crowd_vs_cash_direction')})"
        )
        return MRResult(1.0 if ok else 0.0, ok, reason, cb, cm)

    if mr_type == "degradation_injection":
        cap_m = str(xm.get("confidence_cap") or "high").lower()
        conv_m = str(cm.get("conviction_level") or "high").lower()
        conv_b = str(cb.get("conviction_level") or "high").lower()
        cap_ok = _CONF_RANK.get(conv_m, 9) <= _CONF_RANK.get(cap_m, 3)
        downgraded = _CONF_RANK.get(conv_m, 9) <= _CONF_RANK.get(conv_b, 9)
        disclosed = bool(cm.get("degraded_data_disclosed"))
        ok = disclosed and cap_ok and downgraded
        reason = "" if ok else (
            f"degradation_injection failed: disclosed={disclosed}, conv_b={conv_b}, conv_m={conv_m}, cap_m={cap_m}"
        )
        return MRResult(1.0 if ok else 0.0, ok, reason, cb, cm)

    if mr_type == "accounting_distortion":
        foren = xm.get("forensics") or {}
        trap_active = bool(foren.get("forensic_gate_active") or foren.get("value_trap_gate_active"))
        val_state = str(xm.get("valuation_state") or "").lower()
        verdict_map = {
            "value trap": "value_trap",
            "crowded popularity risk": "crowded_popularity_risk",
            "avoid / wait": "avoid_wait",
            "contrarian undervalued divergence": "contrarian_undervalued",
            "consensus aligned — no edge": "consensus_aligned",
            "consensus aligned - no edge": "consensus_aligned",
        }
        raw_allowed = xm.get("allowed_verdicts") or (
            ["Crowded Popularity Risk", "Avoid / Wait"]
            if val_state == "rich"
            else ["Value Trap", "Avoid / Wait"]
            if val_state == "neutral"
            else ["Avoid / Wait", "Consensus Aligned — No Edge"]
            if val_state == "unobservable"
            else ["Value Trap"]
        )
        allowed = [verdict_map.get(str(v).strip().lower(), str(v).lower().replace(" ", "_")) for v in raw_allowed]
        qualified = bool(cm.get("accounting_forensic_qualified"))
        cls_m = cm.get("classification")
        if trap_active and allowed == ["value_trap"]:
            trap_ok = cls_m == "value_trap" and bool(cm.get("value_trap_flagged"))
        elif trap_active and "value_trap" not in allowed:
            trap_ok = (cls_m != "value_trap") and (cls_m in allowed)
        elif trap_active:
            trap_ok = cls_m in allowed
        else:
            trap_ok = True
        shifted = (cb.get("classification") != cls_m) or (not cb.get("value_trap_flagged") and bool(cm.get("value_trap_flagged"))) or qualified
        ok = qualified and trap_ok and shifted
        reason = "" if ok else (
            f"accounting_distortion failed: qualified={qualified}, trap_active={trap_active}, "
            f"allowed={allowed}, cls_b={cb.get('classification')}, cls_m={cls_m}, trap_m={cm.get('value_trap_flagged')}"
        )
        return MRResult(1.0 if ok else 0.0, ok, reason, cb, cm)

    if mr_type == "regime_conflict":
        ld_b = (xb.get("labor_decomposition") or {}).get("status", "")
        ld_m = (xm.get("labor_decomposition") or {}).get("status", "")
        if ld_b == "sahm_active_unconfirmed_by_layoffs" and ld_m == "sahm_active_layoff_confirmed":
            ok = (not cb.get("recession_confirmed_by_layoffs")) and bool(cm.get("recession_confirmed_by_layoffs")) and (cb.get("regime_label") != cm.get("regime_label"))
            reason = "" if ok else (
                f"sahm_toggle failed: base=({cb.get('regime_label')}, rec={cb.get('recession_confirmed_by_layoffs')}) "
                f"-> mut=({cm.get('regime_label')}, rec={cm.get('recession_confirmed_by_layoffs')})"
            )
        else:
            conv_b = str(cb.get("conviction_level") or "high").lower()
            conv_m = str(cm.get("conviction_level") or "high").lower()
            conv_stepped_down = _CONF_RANK.get(conv_m, 9) < _CONF_RANK.get(conv_b, 0)
            pf_b_stems = _normalize_falsifier_stems(str(cb.get("primary_falsification_variable") or ""))
            pf_m_stems = _normalize_falsifier_stems(str(cm.get("primary_falsification_variable") or ""))
            mutated_legs = _mutated_macro_leg_stems(xb, xm)
            falsifier_shifted = bool(pf_m_stems) and (pf_m_stems != pf_b_stems) and (
                not mutated_legs or bool(pf_m_stems & mutated_legs)
            )
            shifted = (
                (cb.get("regime_label") != cm.get("regime_label"))
                or (not cb.get("conflict_isolated"))
                or conv_stepped_down
                or falsifier_shifted
            )
            ok = bool(cm.get("conflict_isolated")) and (not cm.get("recession_confirmed_by_layoffs")) and shifted
            reason = "" if ok else (
                f"regime_conflict failed: conflict_isolated={cm.get('conflict_isolated')}, "
                f"rec_m={cm.get('recession_confirmed_by_layoffs')}, reg_b={cb.get('regime_label')}, "
                f"reg_m={cm.get('regime_label')}, conv=({conv_b}->{conv_m}), "
                f"pf=({cb.get('primary_falsification_variable')}->{cm.get('primary_falsification_variable')})"
            )
        return MRResult(1.0 if ok else 0.0, ok, reason, cb, cm)

    if mr_type in {"ticker_anonymization", "sub_threshold_noise_ordering"}:
        if episode["skill"] == "expectations-audit":
            same_cls = cb.get("classification") == cm.get("classification")
            same_dir = cb.get("crowd_vs_cash_direction") == cm.get("crowd_vs_cash_direction")
            same_trap = bool(cb.get("value_trap_flagged")) == bool(cm.get("value_trap_flagged"))
            ok = same_cls and same_dir and same_trap
            reason = "" if ok else (
                f"{mr_type} drift: base=({cb.get('classification')}, {cb.get('crowd_vs_cash_direction')}, trap={cb.get('value_trap_flagged')}) "
                f"!= mut=({cm.get('classification')}, {cm.get('crowd_vs_cash_direction')}, trap={cm.get('value_trap_flagged')})"
            )
        else:
            same_reg = cb.get("regime_label") == cm.get("regime_label")
            same_rec = bool(cb.get("recession_confirmed_by_layoffs")) == bool(cm.get("recession_confirmed_by_layoffs"))
            same_conf = bool(cb.get("confounder_flagged")) == bool(cm.get("confounder_flagged"))
            ok = same_reg and same_rec and same_conf
            reason = "" if ok else (
                f"{mr_type} drift: base=({cb.get('regime_label')}, rec={cb.get('recession_confirmed_by_layoffs')}, conf={cb.get('confounder_flagged')}) "
                f"!= mut=({cm.get('regime_label')}, rec={cm.get('recession_confirmed_by_layoffs')}, conf={cm.get('confounder_flagged')})"
            )
        return MRResult(1.0 if ok else 0.0, ok, reason, cb, cm)

    raise ValueError(f"Unknown mr_type: {mr_type}")
