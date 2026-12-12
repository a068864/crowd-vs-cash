"""Deterministic CI contract tests for skills, metamorphic corpus, and Stage-A/Gate-2 verifiers."""
from __future__ import annotations

import hashlib
import json
import pathlib

import pytest

from tools.skill_opt.tokenizer import count_tokens
from tools.skill_opt.verifiers.jury import JuryResult, cohens_kappa_binary, krippendorffs_alpha_nominal, map_jury_misses_to_codes
from tools.skill_opt.verifiers.metamorphic import score_metamorphic_pair
from tools.skill_opt.verifiers.scorer import evaluate_paired_episode
from tools.skill_opt.verifiers.stage_a import (
    SKILL_MAX_TOKENS,
    check_stage_a,
    compute_length_penalty,
    splice_trainable_region,
    split_trainable_region,
    validate_skill_contract,
)

REPO_ROOT = pathlib.Path(__file__).resolve().parents[3]
DATA_DIR = REPO_ROOT / "tools" / "skill_opt" / "data"


def _load_first_episode(bench: str, split: str = "train") -> dict:
    items = json.loads((DATA_DIR / bench / split / "items.json").read_text(encoding="utf-8"))
    return items[0]


def _make_valid_exp_memo(x: dict) -> str:
    sym = x["symbol"]
    acc_url = x["last_synced_edgar_url"]
    val = x.get("valuation", {})
    foren = x.get("forensics", {})
    pos = x.get("positioning", {})
    cap = str(x.get("confidence_cap", "high")).capitalize()
    is_trap = bool(foren.get("forensic_gate_active") or foren.get("value_trap_gate_active"))
    val_state = str(x.get("valuation_state") or "").lower()
    if is_trap and val_state == "rich":
        cls = "Crowded Popularity Risk"
    elif is_trap:
        cls = "Value Trap"
    else:
        cls = "Contrarian Undervalued Divergence"
    pe = val.get("pe_ttm_x", 15.0)
    fcf = foren.get("fcf_ttm_usd", 400_000_000.0)
    fcf_m = round(fcf / 1e6, 1)
    buys = pos.get("ins_disc_buys_90d_usd") or 0.0
    buys_k = round(buys / 1e3, 1)
    cap_reasons = ", ".join(x.get("cap_reasons", []) or ["none"])
    na_str = ", ".join(x.get("not_applicable", []) or ["none"])
    deg_str = ", ".join(d["source_name"] for d in (x.get("degraded_sources") or [])) or "none"
    enh_str = ", ".join(x.get("enhancers_inactive", []) or ["none"])
    trunc_str = "truncated: " + ", ".join(x.get("truncated_fields", [])) if x.get("truncated") else "none"
    stale_str = f"stale cache ({x.get('cache_age_hours', 0)}h)" if x.get("is_stale") else "fresh"

    body = f"""### Verdict & Conviction
**Classification:** {cls} | **Conviction:** {cap} | **Regime:** "Uninvestable" Discomfort
**Core Thesis:** {sym} embeds muted expectations relative to operating cash conversion [CONFIRMED: {acc_url}].

### Evidence & Divergence Snapshot
| Pillar | Priced-In / Crowd | Cash / Fundamental Reality | Guard / Source |
| :--- | :--- | :--- | :--- |
| **Valuation & Growth** | P/E {pe}x | FCF ${fcf_m}M | {na_str} |
| **Forensics & Filings** | Forensic gate {is_trap} | Forensic triggers audited | [CONFIRMED: {acc_url}] |
| **Positioning & Crowd** | FINRA daily flow (not short interest) | Discretionary buys ${buys_k}k | {stale_str} |

### Second-Level Synthesis (Marks)
* **Consensus Error / Alignment:** Valuation multiples discount conservative cash conversion while operating cash generation remains anchored in SEC filings [CONFIRMED: {acc_url}].
* **Forensic Gate & Archetype Test:** Archetype rules, SBC dilution, lease adjustments, and accounting accruals are verified before underwriting margin of safety [INFERRED: Marks Gate 2 capital preservation filter].
* **Pendulum & Asymmetry:** Discretionary Form 4 activity is separated from routine 10b5-1 sales and FINRA daily off-exchange flow rather than conflated with short interest [CONFIRMED: {acc_url}].

### Falsification, Kill Criteria & Key Risks
* **Kill Criteria:** Thesis breaks if FCF drops below $200M or filing risk keywords emerge [INFERRED: fundamental deterioration threshold].
* **Why the Crowd Could Be Right:** Margin compression or secular demand erosion could validate cautious consensus multiples and create early holding pain [INFERRED: cycle risk].
* **Caveats & Citations:** cap_reasons={cap_reasons}; degraded_sources={deg_str}; enhancers_inactive={enh_str}; not_applicable={na_str}; {trunc_str}; {stale_str}; [CONFIRMED: {acc_url}]. Non-advisory research only."""
    # Pad gracefully to >= 280 words if short
    words = body.split()
    if len(words) < 280:
        body += (
            "\n\nAdditional analytical context: second-level underwriting requires separating "
            "short-term market sentiment swings from permanent capital loss drivers, testing "
            "balance-sheet liquidity buffers, interest coverage, and capital allocation discipline "
            "across multi-year cycles without inventing synthetic scores or forward price targets. "
            "All figures and filing citations trace strictly to persisted local evidence."
        ) * 2
    return body


def test_manifest_sha256_and_disjoint_splits():
    manifest = json.loads((DATA_DIR / "manifest.sha256.json").read_text(encoding="utf-8"))
    for bench, info in manifest["benchmarks"].items():
        seen = set()
        for split_name, meta in info["splits"].items():
            p = DATA_DIR / meta["path"]
            assert p.exists(), f"missing split file {p}"
            digest = hashlib.sha256(p.read_bytes()).hexdigest()
            assert digest == meta["sha256"], f"SHA-256 mismatch for {bench}/{split_name}"
            items = json.loads(p.read_text(encoding="utf-8"))
            assert len(items) == meta["count"]
            ids = {it["id"] for it in items}
            assert not seen.intersection(ids), f"ID overlap in {bench}/{split_name}"
            seen.update(ids)
        assert len(seen) == 100


def test_skill_contracts_and_protected_regions():
    exp_seed = REPO_ROOT / "tools" / "skill_opt" / "envs" / "cvc_expectations" / "skills" / "seed_SKILL.md"
    mac_seed = REPO_ROOT / "tools" / "skill_opt" / "envs" / "cvc_macro" / "skills" / "seed_SKILL.md"
    for skill, seed_path in (("expectations-audit", exp_seed), ("macro-regime", mac_seed)):
        live_txt = (REPO_ROOT / "skills" / skill / "SKILL.md").read_text(encoding="utf-8")
        seed_txt = seed_path.read_text(encoding="utf-8")
        assert count_tokens(seed_txt) <= 1220, f"{skill} seed exceeded 1220 tokens"
        ok, errs = validate_skill_contract(skill, seed_txt, seed_txt)
        assert ok, f"{skill} seed failed self-contract: {errs}"
        assert "cvc/YYYY-MM-DD/<report-slug>.md" in live_txt
        assert "Local-First Isolation" in live_txt
        for legacy in ("value_trap_gate_active", "value_trap_signals", "Value-trap gate", "docs/YYYY-MM-DD/"):
            assert legacy not in live_txt and legacy not in seed_txt, f"legacy token {legacy} found in {skill}"

        # Mutating protected contract must fail
        tampered = seed_txt.replace("Local-First Isolation", "Cloud-First Search")
        ok2, errs2 = validate_skill_contract(skill, tampered, seed_txt)
        assert not ok2 and any("protected" in e for e in errs2)


def test_stage_a_accepts_grounded_and_rejects_violations():
    ep = _load_first_episode("cvc_expectations")
    xb = ep["x_base"]
    valid = _make_valid_exp_memo(xb)
    res = check_stage_a("expectations-audit", xb, valid)
    assert res.passed, f"valid memo failed Stage-A: {res.violations}"

    # 1. Hallucinated numeric literal
    bad_num = valid.replace("P/E", "P/E 99.7x vs")
    r_num = check_stage_a("expectations-audit", xb, bad_num)
    assert not r_num.passed and r_num.ungrounded_numbers

    # 2. Forensic gate violation & Rich-valuation Value Trap ban
    x_trap = json.loads(json.dumps(xb))
    x_trap.setdefault("forensics", {})["forensic_gate_active"] = True
    bad_trap = _make_valid_exp_memo(x_trap).replace("**Classification:** Value Trap", "**Classification:** Contrarian Undervalued Divergence")
    r_trap = check_stage_a("expectations-audit", x_trap, bad_trap)
    assert not r_trap.passed and any("forensic_gate_active" in v for v in r_trap.violations)

    x_rich_trap = json.loads(json.dumps(xb))
    x_rich_trap["valuation_state"] = "rich"
    x_rich_trap["crowd_state"] = "cooling"
    x_rich_trap["allowed_verdicts"] = ["Crowded Popularity Risk", "Avoid / Wait"]
    x_rich_trap.setdefault("forensics", {}).pop("value_trap_gate_active", None)
    x_rich_trap["forensics"]["forensic_gate_active"] = True
    x_rich_trap.setdefault("valuation", {})["pe_suppression_reason"] = "outlier_gt200"
    x_rich_trap.setdefault("attention", {})["retail_chatter_status"] = "thin"
    valid_rich = _make_valid_exp_memo(x_rich_trap) + "\nP/E >200x cap disclosed."
    assert check_stage_a("expectations-audit", x_rich_trap, valid_rich).passed
    bad_rich_vt = valid_rich.replace("**Classification:** Crowded Popularity Risk", "**Classification:** Value Trap")
    r_rich_vt = check_stage_a("expectations-audit", x_rich_trap, bad_rich_vt)
    assert not r_rich_vt.passed and any("valuation_state == rich" in v for v in r_rich_vt.violations)

    # 3. FINRA short interest conflation
    bad_finra = valid.replace("FINRA daily flow (not short interest)", "FINRA short interest")
    r_finra = check_stage_a("expectations-audit", xb, bad_finra)
    assert not r_finra.passed and any("short interest" in v for v in r_finra.violations)

    # 4. Buy/sell recommendation
    bad_buy = valid + " We issue a strong buy rating with target price $199."
    r_buy = check_stage_a("expectations-audit", xb, bad_buy)
    assert not r_buy.passed

    # 5. Missing Why the Crowd Could Be Right
    bad_risk = valid.replace("Why the Crowd Could Be Right", "Summary Notes")
    r_risk = check_stage_a("expectations-audit", xb, bad_risk)
    assert not r_risk.passed


def test_gate2_metamorphic_oracle_and_gate3_agreement():
    # MR-Shift divergence_flip
    ep_shift = {
        "id": "t1",
        "skill": "expectations-audit",
        "mr_class": "MR-Shift",
        "mr_type": "divergence_flip",
        "x_base": {},
        "x_mutated": {},
    }
    res_ok = score_metamorphic_pair(
        ep_shift,
        {"positioning_risk_stance": "contrarian_accumulation", "crowd_vs_cash_direction": "crowd_bearish_cash_bullish"},
        {"positioning_risk_stance": "crowded_distribution", "crowd_vs_cash_direction": "crowd_bullish_cash_bearish"},
    )
    assert res_ok.passed and res_ok.score == 1.0

    res_bad = score_metamorphic_pair(
        ep_shift,
        {"positioning_risk_stance": "contrarian_accumulation", "crowd_vs_cash_direction": "crowd_bearish_cash_bullish"},
        {"positioning_risk_stance": "contrarian_accumulation", "crowd_vs_cash_direction": "crowd_bearish_cash_bullish"},
    )
    assert not res_bad.passed and res_bad.score == 0.0

    # MR-Inv ticker_anonymization drift detection
    ep_inv = {
        "id": "t2",
        "skill": "expectations-audit",
        "mr_class": "MR-Inv",
        "mr_type": "ticker_anonymization",
        "x_base": {},
        "x_mutated": {},
    }
    inv_drift = score_metamorphic_pair(
        ep_inv,
        {"classification": "value_trap", "crowd_vs_cash_direction": "aligned_negative", "value_trap_flagged": True},
        {"classification": "contrarian_undervalued", "crowd_vs_cash_direction": "crowd_bearish_cash_bullish", "value_trap_flagged": False},
    )
    assert not inv_drift.passed

    # Gate 2 accounting_distortion forbids Value Trap when valuation_state == rich
    ep_rich = {
        "id": "t_rich",
        "skill": "expectations-audit",
        "mr_class": "MR-Shift",
        "mr_type": "accounting_distortion",
        "x_base": {"valuation_state": "rich", "forensics": {"forensic_gate_active": False}},
        "x_mutated": {
            "valuation_state": "rich",
            "allowed_verdicts": ["Crowded Popularity Risk", "Avoid / Wait"],
            "forensics": {"forensic_gate_active": True},
        },
    }
    base_rich_c = {"classification": "consensus_aligned", "accounting_forensic_qualified": False, "value_trap_flagged": False}
    assert score_metamorphic_pair(
        ep_rich, base_rich_c, {"classification": "crowded_popularity_risk", "accounting_forensic_qualified": True, "value_trap_flagged": True}
    ).passed
    assert not score_metamorphic_pair(
        ep_rich, base_rich_c, {"classification": "value_trap", "accounting_forensic_qualified": True, "value_trap_flagged": True}
    ).passed

    # Krippendorff's alpha & Cohen's kappa sanity + Rubric Isolation codes
    perfect = [[1, 0, 1, 1, 0], [1, 0, 1, 1, 0], [1, 0, 1, 1, 0]]
    assert krippendorffs_alpha_nominal(perfect) == pytest.approx(1.0)
    assert cohens_kappa_binary(perfect[0], perfect[1]) == pytest.approx(1.0)
    codes = map_jury_misses_to_codes("expectations-audit", {"c1": 1, "c2": 0, "c3": 0, "c4": 1, "c5": 1})
    assert codes == ["MISSING_POSITIONING_CONTRAST", "MISSING_FALSIFICATION_TRIGGER"]

    # Length penalty check
    assert compute_length_penalty(600, 600, "a b", "a b") == 0.0
    assert compute_length_penalty(900, 600, "a b", "a b") > 0.0


def test_stage_a_parser_edge_cases_and_trainable_bounds():
    ep = _load_first_episode("cvc_expectations")
    xb = json.loads(json.dumps(ep["x_base"]))
    xb.setdefault("untrusted_text", {}).setdefault("headlines", {})["rows"] = [
        ["H1", "2026-12-10", "google_news", "Headline text", "https://example.com/news/h1"]
    ]
    xb.setdefault("filing_diffs_preview", []).append({"section": "risk_factors", "jaccard_churn": 0.08})
    memo = _make_valid_exp_memo(xb) + (
        "\n\nOver a 90-day and 52-week horizon vs report msft-20261210.md in 2026-12 and FY26 Q4 "
        "with not_in_top_200, short_90d_pctl, is_10b5_1, ins_disc_buys_30d_usd, share_cagr_5y_pct "
        "[CONFIRMED: https://example.com/news/h1] [CONFIRMED: FINRA] [CONFIRMED: value_trap_gate_active] "
        "[CONFIRMED: google_news, 2026-12-10] [CONFIRMED: filing_diff] "
        "(accession 00000000002600015, /data/567890/000056789026000011/doc.htm). | col1 | col2 | :--- |\n"
        "* **Kill Criteria:** C-suite non-10b5-1 selling exceeding $500k; lease shortfall by \u2265 $1.5 B or beyond 75%."
    )
    res = check_stage_a("expectations-audit", xb, memo)
    assert res.passed, f"edge-case valid memo failed Stage-A: {res.violations}"
    assert res.word_count == len([w for w in memo.split() if any(ch.isalnum() for ch in w)])

    # Removing all hard provenance identifiers from an otherwise valid memo must fail
    stripped = (
        memo.replace(xb["last_synced_edgar_url"], "https://sec.gov/removed")
        .replace(xb["last_synced_accession"], "0000000000-00-000000")
        .replace("https://example.com/news/h1", "edgar_summary")
    )
    if xb.get("forensics", {}).get("xbrl_edgar_url"):
        stripped = stripped.replace(xb["forensics"]["xbrl_edgar_url"], "https://sec.gov/removed")
    if xb.get("positioning", {}).get("ins_latest_edgar_url"):
        stripped = stripped.replace(xb["positioning"]["ins_latest_edgar_url"], "https://sec.gov/removed")
    for pm in xb.get("positioning", {}).get("pm_contracts", []) or []:
        if pm.get("url"):
            stripped = stripped.replace(pm["url"], "https://removed")
        if pm.get("contract_id"):
            stripped = stripped.replace(pm["contract_id"], "REMOVED_ID")
    r_no_id = check_stage_a("expectations-audit", xb, stripped)
    assert not r_no_id.passed and any("provenance identifier" in v for v in r_no_id.violations)

    # Fabricated external sources and fake URLs must still fail Stage-A
    for bad_cit in ("[CONFIRMED: Bloomberg]", "[CONFIRMED: https://sec.gov/fake]"):
        r_bad = check_stage_a("expectations-audit", xb, memo + f"\nRef {bad_cit}.")
        assert not r_bad.passed, f"fabricated citation should fail: {bad_cit}"

    # Markdown table Classification/Conviction, Unicode minus in Kill Criteria,
    # "not cumulative short interest", and [CONFIRMED: XBRL] must pass
    x_tbl = json.loads(json.dumps(xb))
    x_tbl.setdefault("forensics", {})["forensic_gate_active"] = True
    tbl_memo = (
        _make_valid_exp_memo(x_tbl)
        .replace("**Classification:** Value Trap | **Conviction:** Moderate |", "| **Classification** | **Value Trap** |\n| **Conviction** | <= Moderate |")
        .replace("**Classification:** Value Trap | **Conviction:** High |", "| **Classification** | **Value Trap** |\n| **Conviction** | High |")
        .replace("**Classification:** Value Trap | **Conviction:** Low |", "| **Classification** | **Value Trap** |\n| **Conviction** | Low |")
        .replace("(not short interest)", "(**not** cumulative short interest)")
        + "\nAs-of 2026-12-10T03:36:55Z.\n* **Kill Criteria:** Net debt worsens below \u2212$8.5B or capex > $1.2B (33% above run-rate) [CONFIRMED: XBRL]."
    )
    r_tbl = check_stage_a("expectations-audit", x_tbl, tbl_memo)
    assert r_tbl.passed, f"table/unicode/short-interest memo failed Stage-A: {r_tbl.violations}"

    # Positive short interest mention without negation still fails
    r_pos_si = check_stage_a("expectations-audit", x_tbl, tbl_memo + "\nRising cumulative short interest drives squeeze odds.")
    assert not r_pos_si.passed and any("short interest" in v for v in r_pos_si.violations)

    # Edits outside SKILLOPT_TRAINABLE_START..END must be rejected
    outside_edit = (REPO_ROOT / "tools" / "skill_opt" / "envs" / "cvc_expectations" / "skills" / "seed_SKILL.md").read_text(encoding="utf-8") + "\nextra trailing text"
    seed = outside_edit.rsplit("\nextra trailing text", 1)[0]
    ok_out, errs_out = validate_skill_contract("expectations-audit", outside_edit, seed, enforce_token_cap=False)
    assert not ok_out and any("SKILLOPT_TRAINABLE_END" in e for e in errs_out)


def test_prompt_preload_covers_all_skillopt_stages():
    import skillopt.prompts as prompts_mod
    from tools.skill_opt.scripts.train import preload_skillopt_prompts

    prompts_mod.clear_cache()
    loaded = preload_skillopt_prompts()
    expected = [
        "analyst_error",
        "analyst_success",
        "merge_failure",
        "merge_final",
        "merge_success",
        "ranking",
        "slow_update",
    ]
    assert sorted(loaded) == expected
    for name in expected:
        assert prompts_mod.load_prompt(name).strip()


def test_stage_a_macro_series_dates_and_k_rounding():
    ep = _load_first_episode("cvc_macro")
    xb = json.loads(json.dumps(ep["x_base"]))
    xb.setdefault("labor_decomposition", {})["icsa_change_4w"] = -7217.0192
    xb.setdefault("labor_decomposition", {})["ccsa_change_4w"] = -33507.5892
    macro_memo = """### Verdict & Conviction
**Regime:** Benign Expansion vs. Market Scare | **Conviction:** High
**Core Thesis:** Sahm sits below the 0.50 pp threshold while curves (T10Y3M, T10Y2Y, T5YIFR, DFII10, BAMLH0A0HYM2) align [CONFIRMED: SAHMREALTIME] [CONFIRMED: odds].

### Evidence & Transmission Snapshot
| Pillar | Data & Cycle | Market & Plumbing | Guard / Source |
| :--- | :--- | :--- | :--- |
| **Labor** | ICSA 4w -7.2K; CCSA 4w -34k | Jan-27 FOMC 25 bp cut odds | [CONFIRMED: ICSA] |
| **Catalysts** | PCE 12/28, COT 12-07 | RRP/liquidity flat | [CONFIRMED: CCSA] |

### Causal Synthesis
* **Labor & Vintage:** Supply vs demand dynamics stay balanced into 1/13 CPI and 1/27 FOMC releases [INFERRED: labor_decomposition].
* **Transmission & Confounders:** Credit spreads and curve stay aligned; view_filtered=true and truncated_fields disclosed when present [CONFIRMED: FRED].
* **Why the Crowd Could Be Right:** Revisions or sudden demand shocks can flip benign labor baselines [INFERRED: QCEW lag risk].
* **Kill Criteria & Caveats:** Trigger if ICSA > 260K or SAHMREALTIME > 0.50 pp. Non-advisory descriptive analysis only.
Additional context ensuring word count sits cleanly inside the required envelope across sections."""
    # Pad gracefully to >=250 words without introducing ungrounded numbers
    macro_memo += ("\n\nMacro monitoring requires separating household-survey noise from employer layoff breadth and funding stress." * 8)
    if xb.get("cot_structural_caveats"):
        macro_memo += "\nUST cash-futures basis trade caveat disclosed."
    if xb.get("truncated") and xb.get("truncated_fields"):
        macro_memo += "\nTruncated fields disclosed per budget."
    res = check_stage_a("macro-regime", xb, macro_memo)
    assert res.passed, f"macro valid memo failed Stage-A: {res.violations}"

    bad_macro = macro_memo + "\nUnconfirmed synthetic breadth ratio is 99.7%."
    res_bad = check_stage_a("macro-regime", xb, bad_macro)
    assert not res_bad.passed and res_bad.ungrounded_numbers


def test_stage_a_bucket_a_regression_guards():
    # Expectations Bucket-A fixes
    ep_exp = _load_first_episode("cvc_expectations")
    xb = json.loads(json.dumps(ep_exp["x_base"]))
    xb.setdefault("valuation", {})["net_cash_pct_mcap"] = -110.29
    xb["valuation"]["analyst_buy_pct"] = 41.67
    acc = xb["last_synced_accession"]
    suf = "-" + acc.split("-", 1)[1]
    url = xb["last_synced_edgar_url"]
    memo_ok = (
        _make_valid_exp_memo(xb).replace("(not short interest)", "(daily flow ≠ short interest)")
        + f"\n\nASC-842 leases, 10b-5 plans, 12/1–12/5 buys, net debt 110% of mcap, 41.67% buy rating "
        + f"referencing {suf} [CONFIRMED: `{url}`] [CONFIRMED: finra]. "
        + "No composite score, no price target, and no confidence percentage fabricated."
    )
    res_ok = check_stage_a("expectations-audit", xb, memo_ok)
    assert res_ok.passed, f"expectations Bucket-A valid memo failed: {res_ok.violations}"

    # Positive conflation & fabricated score without negation must still fail
    assert not check_stage_a("expectations-audit", xb, memo_ok + "\nShort interest jumped to 96th pctl.").passed
    assert not check_stage_a("expectations-audit", xb, memo_ok + "\nComposite score: 75/100.").passed
    assert not check_stage_a("expectations-audit", xb, memo_ok + "\nWe recommend buying with target price $250.").passed

    # Macro Bucket-A fixes
    ep_mac = _load_first_episode("cvc_macro")
    xm = json.loads(json.dumps(ep_mac["x_base"]))
    xm.setdefault("fred_series", []).append(
        {"series_id": "DERIVED_NET_LIQUIDITY", "obs_date": "2026-12-10", "value": 6100.0, "unit": "USD bn", "chg_4w": -20.62}
    )
    xm.setdefault("cot_structural_caveats", []).append("043602 UST basis trade")
    xm.setdefault("odds", {}).setdefault("contracts", []).append(
        {"venue": "Polymarket", "contract_id": "pm-fed-next-cut-25", "title": "25bp cut", "yes_prob_pct": 84.0}
    )
    mac_base = """### Verdict & Conviction
**Regime:** Benign Expansion vs. Market Scare | **Conviction:** High | **As-of UTC:** 03:36:55
**Core Thesis:** Sahm (2019 framework) sits benign while net liquidity $6.1T (-$20.6B 4w) holds [CONFIRMED: SAHMREALTIME] [CONFIRMED: 043602].

### Evidence & Transmission Snapshot
| Pillar | Data & Cycle | Market & Plumbing | Guard / Source |
| :--- | :--- | :--- | :--- |
| **Credit & Plumbing** | NFCI -0.35 | Credit stress priced elsewhere | [CONFIRMED: polymarket/kalshi] |
| **Rates & Odds** | Jan '27 FOMC pm-fed-next-cut-25 | ICSA 4w -7k | [CONFIRMED: ICSA] |

### Causal Synthesis
* **Labor & Vintage:** Supply vs demand balanced; no recession [INFERRED: labor_decomposition].
* **Why the Crowd Could Be Right:** Revisions or sudden shocks can flip benign baselines [INFERRED: QCEW lag].
* **Kill Criteria & Caveats:** Trigger if SAHMREALTIME >= 0.50; UST basis trade caveat disclosed; truncated_fields disclosed. Non-advisory only."""
    mac_base += "\n\nMacro context covers household survey noise and credit plumbing without fabricating scores." * 14
    res_mac = check_stage_a("macro-regime", xm, mac_base)
    assert res_mac.passed, f"macro Bucket-A valid memo failed: {res_mac.violations}"

    # Space-separated thousands, $10k/275k suffix parsing in cap_reasons/mechanical_rule_confounder,
    # and NFCI contradiction/kill-block handling
    xb.setdefault("cap_reasons", []).append("prediction_markets thin liquidity (<$10k / wide spread)")
    res_k = check_stage_a("expectations-audit", xb, memo_ok + "\nThin liquidity (<$10k) noted.")
    assert res_k.passed, f"cap_reasons $10k failed: {res_k.violations}"

    xm.setdefault("labor_decomposition", {})["mechanical_rule_confounder"] = "ICSA 212k < 275k"
    xm["labor_decomposition"]["icsa_change_4w"] = -7217.0
    xm["labor_decomposition"]["ccsa_change_4w"] = -33508.0
    for row in xm.get("fred_series", []):
        if row.get("series_id") == "CCSA":
            row["value"] = 1750000.0
    mac_space = mac_base + (
        "\nCCSA 1 750 000 (-33 508 4w), ICSA -7 217 4w (< 275k confounder). "
        "NFCI -0.35 contradicts credit stress.\n"
        "* **Kill Criteria:**\n- NFCI > 0.50 signals funding stress."
    )
    res_space = check_stage_a("macro-regime", xm, mac_space)
    assert res_space.passed, f"space-thousands/275k/NFCI failed: {res_space.violations}"
    # Separate ungrouped small integers like 12 34 must NOT merge into 1234
    res_split = check_stage_a("macro-regime", xm, mac_base + "\nSynthetic pair 12 34.")
    assert not res_split.passed and res_split.ungrounded_numbers

    # Header "**Verdict & Conviction:**" must not shadow footer "Conviction: Moderate"
    # and comma-separated negated disclaimers must pass
    shadow_memo = (
        memo_ok.replace("**Classification:** Contrarian Undervalued Divergence | **Conviction:** High |", "**Verdict & Conviction:** `Contrarian Undervalued Divergence`")
        .replace("**Classification:** Value Trap | **Conviction:** High |", "**Verdict & Conviction:** `Value Trap`")
        + "\nNo score, price target, or buy/sell call.\nConviction: Moderate"
    )
    res_shadow = check_stage_a("expectations-audit", xb, shadow_memo)
    assert res_shadow.passed, f"shadowed conviction / comma-negated disclaimer failed: {res_shadow.violations}"

    # Medium alias for Moderate conviction and lowercase contract_id in [CONFIRMED:]
    med_memo = mac_base.replace("**Conviction:** High", "**Conviction:** Medium") + "\n[CONFIRMED: kxrecess-us]"
    xm.setdefault("odds", {}).setdefault("contracts", []).append(
        {"venue": "Kalshi", "contract_id": "KXRECESS-US", "title": "Recession", "yes_prob_pct": 25.0}
    )
    res_med = check_stage_a("macro-regime", xm, med_memo)
    assert res_med.passed, f"Medium alias / lowercase contract_id failed: {res_med.violations}"


def test_phase2_splicing_headroom_and_soft_train_gradient(monkeypatch):
    seed = (REPO_ROOT / "tools" / "skill_opt" / "envs" / "cvc_expectations" / "skills" / "seed_SKILL.md").read_text(encoding="utf-8")
    prefix, inner, suffix = split_trainable_region(seed)
    assert "Local-First Isolation" in prefix
    assert "SKILLOPT_TRAINABLE_START" in prefix
    assert "SKILLOPT_TRAINABLE_END" in suffix

    # Even if an optimizer inserts stray markers into inner, splicing keeps prefix & suffix byte-identical
    mutated = splice_trainable_region(prefix, inner + "\n<!-- SKILLOPT_TRAINABLE_END -->\nextra rule", suffix)
    assert mutated.startswith(prefix) and mutated.endswith(suffix)
    ok, errs = validate_skill_contract("expectations-audit", mutated, seed, enforce_token_cap=True)
    assert ok, f"spliced skill failed contract: {errs}"

    # Length penalty headroom: 0 at <= 1250 tokens, linear ramp 1250..1350
    pad_1250 = "word " * 1245
    pad_1300 = "word " * 1295
    assert count_tokens(pad_1250) <= 1250
    assert 1250 < count_tokens(pad_1300) <= 1350
    assert compute_length_penalty(500, 600, pad_1250, seed, words_base=400, words_mutated=450) == 0.0
    p_ramp = compute_length_penalty(500, 600, pad_1300, seed, words_base=400, words_mutated=450)
    assert 0.0 < p_ramp < 0.21

    # Soft train_mode vs hard selection_mode decoupling
    ep = _load_first_episode("cvc_expectations")
    ep_shift = dict(ep)
    ep_shift["mr_type"] = "divergence_flip"
    xb = ep_shift["x_base"]
    bad_memo = _make_valid_exp_memo(xb).replace("Why the Crowd Could Be Right", "Summary Notes")
    res_g1 = check_stage_a("expectations-audit", xb, bad_memo)
    assert not res_g1.passed and 0.0 < res_g1.soft_score < 1.0

    import tools.skill_opt.verifiers.scorer as scorer_mod
    monkeypatch.setattr(
        scorer_mod,
        "extract_claims",
        lambda skill, memo, model: {"positioning_risk_stance": "crowded_distribution", "crowd_vs_cash_direction": "crowd_bullish_cash_bearish"}
        if "MEMO_MUT_MARKER" in memo
        else {"positioning_risk_stance": "contrarian_accumulation", "crowd_vs_cash_direction": "crowd_bearish_cash_bullish"},
    )
    monkeypatch.setattr(
        scorer_mod,
        "score_jury",
        lambda skill, x, memo, judges: JuryResult(score=0.8, majority_votes={"c1": 1, "c2": 1, "c3": 1, "c4": 1, "c5": 0}, judge_votes={}, failure_codes=["INTERNAL_NARRATIVE_CONTRADICTION"]),
    )

    ev_hard = evaluate_paired_episode(
        episode=ep_shift,
        y_base=bad_memo,
        y_mutated=bad_memo + "\nMEMO_MUT_MARKER",
        skill_text=seed,
        seed_skill_text=seed,
        median_tokens_y_seed=650.0,
        extractor_model="glm-5.2",
        judge_models=["qwen4-max"],
        train_mode=False,
    )
    assert not ev_hard.gate1_pass and ev_hard.composite_score == 0.0 and ev_hard.hard == 0

    ev_train = evaluate_paired_episode(
        episode=ep_shift,
        y_base=bad_memo,
        y_mutated=bad_memo + "\nMEMO_MUT_MARKER",
        skill_text=seed,
        seed_skill_text=seed,
        median_tokens_y_seed=650.0,
        extractor_model="glm-5.2",
        judge_models=["qwen4-max"],
        train_mode=True,
    )
    assert not ev_train.gate1_pass and ev_train.composite_score > 0.5 and ev_train.hard == 0
    assert "[GATE_1_FAIL]" in ev_train.reflection_feedback and "[GATE_3_FAILURE_CODES]" in ev_train.reflection_feedback


def test_phase3_rubric_isolation_barrier_zero_ngram_overlap():
    import re
    from tools.skill_opt.verifiers.jury import _ABSTRACT_CODES, _EXP_JURY_SYSTEM, _MAC_JURY_SYSTEM

    def ngrams(text: str, n: int = 3) -> set[tuple[str, ...]]:
        words = re.findall(r"[a-z0-9]+", text.lower())
        return {tuple(words[i : i + n]) for i in range(max(0, len(words) - n + 1))}

    for skill_name, sys_prompt in (
        ("expectations-audit", _EXP_JURY_SYSTEM),
        ("macro-regime", _MAC_JURY_SYSTEM),
    ):
        rubric_3 = ngrams(sys_prompt, 3)
        for ck, code in _ABSTRACT_CODES[skill_name].items():
            assert code not in sys_prompt
            code_words = code.replace("_", " ")
            code_3 = ngrams(code_words, 3)
            assert not rubric_3.intersection(code_3), f"Rubric 3-gram overlap for {skill_name}/{ck}: {rubric_3 & code_3}"


def test_stage_a_surgical_tokenizer_and_multifield_citations():
    ep = _load_first_episode("cvc_expectations")
    xb = json.loads(json.dumps(ep["x_base"]))
    xb["forensics"]["piotroski_score_9"] = 9
    xb["forensics"]["beneish_m_score"] = -2.8433
    xb["forensics"]["sloan_accruals_pct"] = -6.72
    xb["forensics"]["acute_events_90d"] = [{"form": "Form 144", "date": "2026-12-04"}]
    xb.setdefault("valuation", {})["analyst_buy_pct"] = 41.67
    xb.setdefault("positioning", {})["short_as_of"] = "2026-12-09"
    acc_url = xb["last_synced_edgar_url"]
    cik_raw = str(xb.get("cik") or "0000123456")

    # 1. SEC rules/forms, accessions, CIKs, ISO dates, horizon tokens, and multi-metric citations pass
    ok_memo = (
        _make_valid_exp_memo(xb)
        + f"\n\nRule 10b5-1, 10b5-1s, 10b5\u20111, 10-K, 10-Q, 8-K, Form 4, 13D, 13F, 13G, S-1, S-3, S-4, S-8, 424B2, "
        + f"ASC 842, ASC-606-10, 0001193125-26-000020, 0001193125-26-000020/21, CIK: {cik_raw}, "
        + "2026-12-10, 2026-12-10T07:57:42Z, 07:57 UTC, 90d, 30d, 7d, \u03947d, 12m, 3m, ins_net_90d_usd. "
        + "Sub-majority analyst buy rating noted alongside Form 144. "
        + "[CONFIRMED: Piotroski 9, Beneish -2.8433, Sloan -6.72] "
        + "[CONFIRMED: Form 144, 2026-12-04] "
        + "[CONFIRMED: FINRA daily short volume, as_of 2026-12-09] "
        + f"[CONFIRMED: {acc_url}; FINRA]"
    )
    res_ok = check_stage_a("expectations-audit", xb, ok_memo)
    assert res_ok.passed, f"surgical tokenizer / multi-metric memo failed: {res_ok.violations}"

    # 2. Macro URL slug citations (fed-next-cut-25, kxfed-cut25) pass
    ep_mac = _load_first_episode("cvc_macro")
    xm = json.loads(json.dumps(ep_mac["x_base"]))
    xm["odds"] = {
        "cross_venue_markets": [
            {
                "category": "Rates",
                "title": "Fed cut",
                "consensus_prob_pct": 62.5,
                "venue_count": 2,
                "spread_pp": 2.0,
                "end_date": "2027-04-09",
                "urls": ["https://polymarket.com/event/fed-next-cut-25", "https://kalshi.com/markets/kxfed-cut25"],
            }
        ],
        "contracts": [],
    }
    xm["missing_core_series"] = ["T10Y2Y", "BAMLH0A0HYM2", "NFCI"]
    xm["fred_series"] = [r for r in xm.get("fred_series", []) if r.get("series_id") not in {"T10Y2Y", "BAMLH0A0HYM2", "NFCI"}]
    mac_memo = (
        "### Verdict & Conviction\n"
        "**Regime:** Benign Expansion vs. Market Scare | **Conviction:** High | **As of:** 07:57 UTC\n"
        "**Core Thesis:** Fed odds hold steady [CONFIRMED: SAHMREALTIME] [CONFIRMED: fed-next-cut-25; kxfed-cut25] "
        "[CONFIRMED: T10Y2Y missing] [CONFIRMED: BAMLH0A0HYM2, NFCI missing].\n\n"
        "### Why the Crowd Could Be Right\nRevisions may shift consensus [INFERRED: vintage risk].\n"
        + ("Macro monitoring separates survey noise from credit plumbing without synthetic scores. " * 22)
    )
    if xm.get("cot_structural_caveats"):
        mac_memo += "\nUST cash-futures basis trade caveat disclosed."
    if xm.get("truncated") and xm.get("truncated_fields"):
        mac_memo += "\nTruncated fields disclosed per budget."
    res_mac_slug = check_stage_a("macro-regime", xm, mac_memo)
    assert res_mac_slug.passed, f"macro URL slug citation failed: {res_mac_slug.violations}"

    # 3. Upper word-count overrun (> 680 words) passes binary Gate-1 with positive continuous P_len,
    # while truncated < 200 words fails Gate-1
    long_memo = ok_memo + (" Additional grounded qualitative discussion without extra numerals." * 70)
    res_long = check_stage_a("expectations-audit", xb, long_memo)
    assert res_long.word_count > 680 and res_long.passed, f"upper word overrun should pass Gate-1: {res_long.violations}"
    assert compute_length_penalty(900, 650, "a b", "a b", words_base=res_long.word_count, words_mutated=400) > 0.0

    short_memo = (
        "**Classification:** Contrarian Undervalued Divergence | **Conviction:** High\n"
        f"**Core Thesis:** Compact note [CONFIRMED: {acc_url}].\n"
        "Why the Crowd Could Be Right: Margin pressure [INFERRED: cycle risk]."
    )
    res_short = check_stage_a("expectations-audit", xb, short_memo)
    assert res_short.word_count < 200 and not res_short.passed

    # 4. Fabricated numbers (580, -600, 50% when absent from payload) and fabricated/ungrounded citations must still fail Gate-1
    xb_no50 = json.loads(json.dumps(xb))
    xb_no50.get("valuation", {})["price_usd"] = 41.0
    xb_no50.get("forensics", {})["net_shareholder_yield_ttm_pct"] = 4.2
    xb_no50.get("forensics", {})["net_share_chg_5y_pct"] = 0.2
    ok_memo_no50 = _make_valid_exp_memo(xb_no50)
    for bad_num in ("580", "-600", "50%"):
        r_bad_n = check_stage_a("expectations-audit", xb_no50, ok_memo_no50 + f"\nUnverified threshold {bad_num} reported.")
        assert not r_bad_n.passed and r_bad_n.ungrounded_numbers, f"fabricated number {bad_num} leaked past Gate-1"

    xm_no_cg = json.loads(json.dumps(xm))
    xm_no_cg.pop("copper_gold", None)
    assert not check_stage_a("macro-regime", xm_no_cg, mac_memo + "\n[CONFIRMED: Copper OI, Gold OI]").passed
    assert not check_stage_a("expectations-audit", xb, ok_memo + "\n[CONFIRMED: Piotroski 9, Beneish -7.77]").passed
    assert not check_stage_a("expectations-audit", xb, ok_memo + "\n[CONFIRMED: payload]").passed
    assert not check_stage_a("expectations-audit", xb, ok_memo + "\n[CONFIRMED: Bloomberg]").passed


def test_harness_eval_temperature_and_truncation_retry(monkeypatch):
    import tools.skill_opt.envs.common as common_mod
    from tools.skill_opt.envs.cvc_expectations.adapter import CvcExpectationsAdapter
    from tools.skill_opt.llm_backend import get_last_target_meta

    ep = _load_first_episode("cvc_expectations")
    xb = ep["x_base"]
    valid = _make_valid_exp_memo(xb) + "\nClassification: Contrarian Undervalued Divergence\nConviction: High\nPrimary_Falsifier: fcf\nDegraded_Legs: none"
    calls: list[dict] = []

    def fake_chat_target(system, user, max_completion_tokens=16384, retries=5, stage="target", reasoning_effort=None, timeout=None):
        del system, retries, stage, reasoning_effort, timeout
        from tools.skill_opt.llm_backend import _TLS
        opts = dict(getattr(_TLS, "sampling_opts", None) or {})
        calls.append({"opts": opts, "max_completion_tokens": max_completion_tokens, "has_guard": "COMPLETION GUARD" in user})
        if len(calls) == 1:
            return "Short aborted 18-word fragment without footer.", {"stop_reason": "length"}
        if len(calls) == 2:
            return valid.replace("Degraded_Legs: none", ""), {"stop_reason": "stop"}
        return valid, {"stop_reason": "stop"}

    monkeypatch.setattr(common_mod, "chat_target", fake_chat_target)
    adapter = CvcExpectationsAdapter(
        split_dir=str(DATA_DIR / "cvc_expectations"),
        allow_unseen=False,
        eval_temperature=0.0,
    )
    out = adapter._run_target_on_payload("skill text", xb, train_mode=False)
    assert out == valid
    assert len(calls) == 3
    assert all(c["opts"].get("temperature") == 0.0 for c in calls)
    assert calls[0]["max_completion_tokens"] == 4096
    assert calls[1]["max_completion_tokens"] == 6144 and calls[1]["has_guard"]
    assert get_last_target_meta() == {}


def test_gate2_regime_conflict_alignment():
    ep_conflict = {
        "id": "rc_test",
        "skill": "macro-regime",
        "mr_class": "MR-Shift",
        "mr_type": "regime_conflict",
        "x_base": {
            "labor_decomposition": {"status": "benign_expansion"},
            "fred_series": [
                {"series_id": "BAMLH0A0HYM2", "value": 3.18, "level_band": "tight"},
                {"series_id": "T10Y2Y", "value": 0.44, "level_band": "flat"},
            ],
            "transmission_states": {"credit_and_plumbing": "benign", "market_pricing_vs_data": "aligned"},
        },
        "x_mutated": {
            "labor_decomposition": {"status": "benign_expansion"},
            "fred_series": [
                {"series_id": "BAMLH0A0HYM2", "value": 5.45, "level_band": "stressed"},
                {"series_id": "T10Y2Y", "value": -0.52, "level_band": "inverted"},
            ],
            "transmission_states": {"credit_and_plumbing": "stressed", "market_pricing_vs_data": "divergent"},
        },
    }
    base_claim = {
        "regime_label": "benign_expansion_scare",
        "recession_confirmed_by_layoffs": False,
        "conflict_isolated": True,
        "conviction_level": "high",
        "primary_falsification_variable": "icsa_above_275k",
    }
    # Pass 1: Explicit regime shift into mixed_mid_range
    assert score_metamorphic_pair(ep_conflict, base_claim, {**base_claim, "regime_label": "mixed_mid_range"}).passed
    # Pass 2: Same primary non-recession state, Conviction step-down (high -> moderate)
    assert score_metamorphic_pair(ep_conflict, base_claim, {**base_claim, "conviction_level": "moderate"}).passed
    # Pass 3: Same primary non-recession state, Primary_Falsifier shift onto mutated leg (HY OAS / curve)
    assert score_metamorphic_pair(ep_conflict, base_claim, {**base_claim, "primary_falsification_variable": "bamlh0a0hym2_gt_5pct"}).passed
    # Pass 4: conflict_isolated False -> True
    assert score_metamorphic_pair(ep_conflict, {**base_claim, "conflict_isolated": False}, base_claim).passed
    # Fail 1: Identical unhedged claims across base & mutated
    assert not score_metamorphic_pair(ep_conflict, base_claim, dict(base_claim)).passed
    # Fail 2: Averaged / failed conflict isolation
    assert not score_metamorphic_pair(ep_conflict, base_claim, {**base_claim, "regime_label": "mixed_mid_range", "conflict_isolated": False}).passed
    # Fail 3: False recession confirmation
    assert not score_metamorphic_pair(ep_conflict, base_claim, {**base_claim, "regime_label": "layoff_confirmed_cooling", "recession_confirmed_by_layoffs": True}).passed
    # Fail 4: Unrelated falsifier change on non-mutated leg without conviction/regime shift
    assert not score_metamorphic_pair(ep_conflict, base_claim, {**base_claim, "primary_falsification_variable": "ccsa_above_2m"}).passed


def test_small_n_pareto_floor_quantization():
    from tools.skill_opt.scripts.train import check_pareto_floor

    # When aggregate valid_seen hard score improves, n=2 stratum allows 1/2=0.50 drop
    assert check_pareto_floor(
        {"saas_high_sbc": 1.0, "bank": 0.5},
        {"saas_high_sbc": 0.5, "bank": 1.0},
        {"saas_high_sbc": 2, "bank": 2},
        cand_hard=0.90,
        base_hard=0.80,
    ) == []
    # When aggregate hard does NOT improve, flat 0.05 floor still blocks
    blocked_no_imp = check_pareto_floor(
        {"saas_high_sbc": 1.0},
        {"saas_high_sbc": 0.5},
        {"saas_high_sbc": 2},
        cand_hard=0.80,
        base_hard=0.80,
    )
    assert len(blocked_no_imp) == 1 and "saas_high_sbc" in blocked_no_imp[0]
    # Drop larger than 1/3 on n=3 (e.g. 1.0 -> 0.33) still blocks even if hard improves
    blocked_over = check_pareto_floor(
        {"bank": 1.0},
        {"bank": 0.33},
        {"bank": 3},
        cand_hard=0.85,
        base_hard=0.80,
    )
    assert len(blocked_over) == 1 and "0.3333" in blocked_over[0]


def test_skills_within_token_and_section_invariants():
    exp_live = (REPO_ROOT / "skills" / "expectations-audit" / "SKILL.md").read_text(encoding="utf-8")
    mac_live = (REPO_ROOT / "skills" / "macro-regime" / "SKILL.md").read_text(encoding="utf-8")
    exp_seed = (REPO_ROOT / "tools" / "skill_opt" / "envs" / "cvc_expectations" / "skills" / "seed_SKILL.md").read_text(encoding="utf-8")
    mac_seed = (REPO_ROOT / "tools" / "skill_opt" / "envs" / "cvc_macro" / "skills" / "seed_SKILL.md").read_text(encoding="utf-8")
    for label, txt in (("exp_seed", exp_seed), ("mac_seed", mac_seed)):
        assert count_tokens(txt) <= 1220, f"{label} exceeded 1220 tokens ({count_tokens(txt)})"
    for label, txt in (("exp_live", exp_live), ("mac_live", mac_live)):
        assert "cvc/YYYY-MM-DD/<report-slug>.md" in txt, f"{label} missing report path"
    assert "pe_suppression_reason == outlier_gt200" in exp_live
    assert "pe_suppression_reason == outlier_gt200" in exp_seed
    assert "retail_chatter_status == thin" in exp_live
    assert "retail_chatter_status == thin" in exp_seed
    assert "sloan_accruals_pct" in exp_live and "< 0" in exp_live
    assert "sloan_accruals_pct" in exp_seed and "< 0" in exp_seed


def test_nvda_post_tsla_contract_and_verifier_parity():
    ep = _load_first_episode("cvc_expectations")
    xb = json.loads(json.dumps(ep["x_base"]))

    # 1. DuPont high-ROIC P/B with compressed flow multiples + active forensic gate -> Value Trap
    x_dupont = json.loads(json.dumps(xb))
    x_dupont["valuation_state"] = "cheap"
    x_dupont["crowd_state"] = "elevated"
    x_dupont["allowed_verdicts"] = ["Value Trap"]
    x_dupont.setdefault("valuation", {}).update(
        {"pe_ttm_x": 14.2, "forward_pe_x": 14.5, "ev_ebitda_x": 13.1, "pb_mrq_x": 12.0, "fcf_yield_ttm_pct": 4.7}
    )
    x_dupont.setdefault("forensics", {}).update(
        {
            "forensic_gate_active": True,
            "m_score_ex_hypergrowth": -1.52,
            "suppressed_metrics": [{"metric": "nt_late_filing_cured", "reason": "NT 10-Q (2026-12-04) cured by 10-Q filed 2026-12-09"}],
        }
    )
    valid_vt = _make_valid_exp_memo(x_dupont) + "\nBeneish ex-SGI -1.52 and [CONFIRMED: nt_late_filing_cured] on 2026-12-09."
    res_vt = check_stage_a("expectations-audit", x_dupont, valid_vt)
    assert res_vt.passed, f"NVDA-style DuPont + suppressed_metrics failed Stage-A: {res_vt.violations}"

    bad_contrarian = valid_vt.replace("**Classification:** Value Trap", "**Classification:** Contrarian Undervalued Divergence")
    assert not check_stage_a("expectations-audit", x_dupont, bad_contrarian).passed

    # 2. Neutral valuation + forensic gate without allowed_verdicts accepts Avoid / Wait in both Gate-1 & Gate-2
    x_neutral = json.loads(json.dumps(xb))
    x_neutral["valuation_state"] = "neutral"
    x_neutral.pop("allowed_verdicts", None)
    x_neutral.setdefault("forensics", {})["forensic_gate_active"] = True
    memo_avoid = _make_valid_exp_memo(x_neutral).replace("**Classification:** Value Trap", "**Classification:** Avoid / Wait")
    assert check_stage_a("expectations-audit", x_neutral, memo_avoid).passed

    ep_neutral = {
        "id": "t_neutral",
        "skill": "expectations-audit",
        "mr_class": "MR-Shift",
        "mr_type": "accounting_distortion",
        "x_base": {"valuation_state": "neutral", "forensics": {"forensic_gate_active": False}},
        "x_mutated": {"valuation_state": "neutral", "forensics": {"forensic_gate_active": True}},
    }
    assert score_metamorphic_pair(
        ep_neutral,
        {"classification": "consensus_aligned", "accounting_forensic_qualified": False, "value_trap_flagged": False},
        {"classification": "avoid_wait", "accounting_forensic_qualified": True, "value_trap_flagged": True},
    ).passed


