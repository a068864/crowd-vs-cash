"""Gate 1: Deterministic Stage-A Linter, Skill Contract Validator, and Length Penalty."""
from __future__ import annotations

import math
import re
from dataclasses import dataclass, field
from typing import Any

from tools.skill_opt.tokenizer import count_tokens

_CONFIDENCE_RANK = {"low": 1, "moderate": 2, "high": 3}

_PROTECTED_START = "<!-- SKILLOPT_PROTECTED_START:contracts -->"
_PROTECTED_END = "<!-- SKILLOPT_PROTECTED_END:contracts -->"
_TRAINABLE_START = "<!-- SKILLOPT_TRAINABLE_START -->"
_TRAINABLE_END = "<!-- SKILLOPT_TRAINABLE_END -->"
SKILL_MAX_TOKENS = 1350
SKILL_PENALTY_FREE_TOKENS = 1250
SKILL_DISTILL_TARGET_TOKENS = 1150

_EXPECTED_TOOLS = {
    "expectations-audit": ["get_dossier", "get_filing_diff", "scan_watchlist", "get_macro_regime", "sync_ticker"],
    "macro-regime": ["get_macro_regime", "sync_ticker"],
}

_LEGACY_TOKENS = [
    "contrarian-scan",
    "macro-explain",
    "references/",
    "analyze_ticker",
    "get_fundamental_forensics",
    "sync_and_status",
    "manage_watchlist",
    "search_prediction_markets",
    "link_prediction_market",
    "get_ticker_diff",
    "get_watchlist_diff",
    "macro_regime(",
    "value_trap_gate_active",
    "value_trap_signals",
    "Value-trap gate",
]


@dataclass
class StageAResult:
    passed: bool
    violations: list[str] = field(default_factory=list)
    ungrounded_numbers: list[str] = field(default_factory=list)
    ungrounded_citations: list[str] = field(default_factory=list)
    word_count: int = 0
    token_count: int = 0
    soft_score: float = 0.0


def _collect_numeric_leaves(obj: Any, acc: set[float], pctl_vals: set[float]) -> None:
    if isinstance(obj, bool):
        return
    if isinstance(obj, (int, float)) and math.isfinite(obj):
        acc.add(float(obj))
        return
    if isinstance(obj, dict):
        for k, v in obj.items():
            if isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v) and "pctl" in str(k).lower():
                pctl_vals.add(float(v))
            _collect_numeric_leaves(v, acc, pctl_vals)
    elif isinstance(obj, list):
        for v in obj:
            _collect_numeric_leaves(v, acc, pctl_vals)


def _build_grounded_numbers(x_payload: dict) -> tuple[set[float], set[float]]:
    raw: set[float] = set()
    pctl_vals: set[float] = set()
    _collect_numeric_leaves(x_payload, raw, pctl_vals)

    # Also parse numbers embedded in synthesis flags/banner_lines/mechanical_rule_confounder/anchors/disclosures/cap_reasons
    _suf_mult = {"k": 1e3, "m": 1e6, "b": 1e9, "t": 1e12}
    for path_vals in [
        x_payload.get("synthesis", {}).get("extreme_flags", []),
        x_payload.get("synthesis", {}).get("divergence_flags", []),
        x_payload.get("synthesis", {}).get("banner_lines", []),
        x_payload.get("cot_structural_caveats", []),
        x_payload.get("falsification_anchors", []),
        x_payload.get("mandatory_disclosures", []),
        x_payload.get("cap_reasons", []),
        [
            it.get("reason", "") if isinstance(it, dict) else str(it)
            for it in (
                (x_payload.get("suppressed_metrics") or [])
                + ((x_payload.get("forensics") or {}).get("suppressed_metrics") or [])
            )
        ],
        [x_payload.get("labor_decomposition", {}).get("mechanical_rule_confounder", "")],
    ]:
        for s in path_vals or []:
            if isinstance(s, str):
                for m in re.finditer(r"([-+]?)\$?\s*(\d+(?:,\d{3})*(?:\.\d+)?)\s*([kKmMbBtT](?![a-zA-Z]))?", s):
                    try:
                        base_v = float((m.group(1) or "") + m.group(2).replace(",", ""))
                        suf = (m.group(3) or "").lower()
                        raw.add(base_v * _suf_mult.get(suf, 1.0))
                    except ValueError:
                        pass

    grounded: set[float] = set()
    for v in raw:
        grounded.add(v)
        grounded.add(abs(v))
        if abs(v) <= 200.0:
            grounded.add(float(round(v)))
            grounded.add(abs(float(round(v))))
            grounded.add(float(round(v, 1)))
            grounded.add(abs(float(round(v, 1))))
        # Scale large USD/share/claim counts to k/M/B/T
        if abs(v) >= 100.0:
            for mult in (1e-3, 1e-6, 1e-9, 1e-12):
                sv = v * mult
                grounded.add(sv)
                grounded.add(abs(sv))
                if abs(sv) <= 200.0:
                    r1 = float(round(sv, 1))
                    grounded.add(r1)
                    grounded.add(abs(r1))
                    grounded.add(r1 / mult)
                    grounded.add(abs(r1 / mult))
                if 10.0 <= abs(sv) <= 5000.0:
                    r0 = float(round(sv))
                    grounded.add(r0 / mult)
                    grounded.add(abs(r0 / mult))
        # Scale explicit 0..1 ratios (e.g. jaccard_churn) to % and % <-> bps
        if 0.0 < abs(v) < 1.0:
            grounded.add(v * 100.0)
        if 0.0 < abs(v) <= 25.0:
            grounded.add(v * 100.0)  # % -> bps
        if abs(v) >= 1.0:
            grounded.add(v * 0.01)   # bps -> %

    # Unit-aware scaling for FRED series (e.g. USD bn -> $T / $B) and 4w labor deltas (k rounding)
    for row in x_payload.get("fred_series") or []:
        if not isinstance(row, dict):
            continue
        unit = str(row.get("unit", "")).lower()
        unit_mult = 1e9 if ("bn" in unit or "billion" in unit) else (1e6 if ("mn" in unit or "million" in unit) else (1e3 if "thousand" in unit else 1.0))
        if unit_mult > 1.0:
            for num in (row.get("value"), row.get("chg_4w")):
                if isinstance(num, (int, float)) and not isinstance(num, bool) and math.isfinite(num):
                    scaled = float(num) * unit_mult
                    grounded.add(scaled)
                    grounded.add(abs(scaled))
                    grounded.add(float(round(num)) * unit_mult)
                    grounded.add(abs(float(round(num))) * unit_mult)
                    if abs(scaled) >= 1e12:
                        t_r1 = float(round(scaled / 1e12, 1)) * 1e12
                        grounded.add(t_r1)
                        grounded.add(abs(t_r1))
    ld_map = x_payload.get("labor_decomposition") or {}
    for k in ("icsa_change_4w", "ccsa_change_4w"):
        dv = ld_map.get(k)
        if isinstance(dv, (int, float)) and not isinstance(dv, bool) and math.isfinite(dv):
            for r_k in (float(round(dv / 1e3)) * 1e3, float(round(dv / 1e3, 1)) * 1e3):
                grounded.add(r_k)
                grounded.add(abs(r_k))

    # Deterministic derived combinations explicitly allowed by schema/skills
    foren = x_payload.get("forensics") or {}
    val = x_payload.get("valuation") or {}
    pos = x_payload.get("positioning") or {}
    if val.get("pe_suppression_reason") == "outlier_gt200":
        grounded.add(200.0)
    fcf = foren.get("fcf_ttm_usd")
    sbc = foren.get("sbc_ttm_usd")
    ocf = foren.get("ocf_ttm_usd")
    if isinstance(fcf, (int, float)) and isinstance(sbc, (int, float)):
        diff = fcf - sbc
        for mult in (1.0, 1e-6, 1e-9):
            grounded.add(diff * mult)
        if fcf != 0:
            grounded.add((sbc / fcf) * 100.0)
            grounded.add(sbc / fcf)
    if isinstance(ocf, (int, float)) and isinstance(sbc, (int, float)) and ocf != 0:
        grounded.add((sbc / ocf) * 100.0)

    nd = val.get("net_debt_mrq_usd")
    lease = val.get("operating_lease_mrq_usd")
    if isinstance(nd, (int, float)) and isinstance(lease, (int, float)):
        for derived in (nd + lease, -(nd + lease)):
            for mult in (1.0, 1e-6, 1e-9):
                grounded.add(derived * mult)

    buys = pos.get("ins_disc_buys_90d_usd")
    sells = pos.get("ins_disc_sells_90d_usd")
    if isinstance(buys, (int, float)) and isinstance(sells, (int, float)):
        net = buys - sells
        for mult in (1.0, 1e-3, 1e-6):
            grounded.add(net * mult)

    exact_constants = {0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 9.0, 100.0}
    if "labor_decomposition" in x_payload:
        exact_constants.add(0.5)
    for pv in pctl_vals:
        exact_constants.add(float(math.floor(pv)))
        exact_constants.add(float(round(pv)))
    return grounded, exact_constants


def _is_grounded_number(val: float, grounded_pair: tuple[set[float], set[float]]) -> bool:
    grounded, exact_constants = grounded_pair
    for c in exact_constants:
        if abs(val - c) <= 1e-6:
            return True
    for g in grounded:
        tol = max(0.055, 0.002 * abs(g))
        if abs(val - g) <= tol:
            return True
    return False


def _collect_provenance_tokens(x_payload: dict) -> tuple[set[str], set[str]]:
    tokens: set[str] = set()
    hard_ids: set[str] = set()

    def walk(obj: Any) -> None:
        if isinstance(obj, dict):
            for k, v in obj.items():
                if (
                    isinstance(k, str)
                    and len(k) >= 4
                    and k not in {"date", "source", "event", "name", "title", "unit", "urls", "value", "status", "code", "rows"}
                ):
                    tokens.add(k)
                if isinstance(v, str) and k in {
                    "symbol",
                    "cik",
                    "last_synced_accession",
                    "last_synced_edgar_url",
                    "xbrl_edgar_url",
                    "accession_no",
                    "edgar_url",
                    "prev_accession",
                    "prev_edgar_url",
                    "ins_latest_accession",
                    "ins_latest_edgar_url",
                    "contract_id",
                    "url",
                    "series_id",
                    "fred_url",
                    "contract_code",
                    "date",
                    "short_as_of",
                    "as_of_utc",
                    "obs_date",
                    "source",
                    "event",
                    "title",
                }:
                    sv = v.strip()
                    if sv:
                        if k in {
                            "symbol",
                            "cik",
                            "last_synced_accession",
                            "last_synced_edgar_url",
                            "xbrl_edgar_url",
                            "accession_no",
                            "edgar_url",
                            "prev_accession",
                            "prev_edgar_url",
                            "ins_latest_accession",
                            "ins_latest_edgar_url",
                            "contract_id",
                            "url",
                            "series_id",
                            "fred_url",
                            "contract_code",
                            "date",
                            "short_as_of",
                            "as_of_utc",
                            "obs_date",
                            "source",
                            "event",
                        }:
                            tokens.add(sv)
                            if k == "as_of_utc" and re.match(r"^\d{4}-\d{2}-\d{2}", sv):
                                tokens.add(sv[:10])
                        elif k == "title" and len(sv) >= 8:
                            tokens.add(sv)
                        if k in {
                            "last_synced_accession",
                            "last_synced_edgar_url",
                            "xbrl_edgar_url",
                            "accession_no",
                            "edgar_url",
                            "prev_accession",
                            "prev_edgar_url",
                            "ins_latest_accession",
                            "ins_latest_edgar_url",
                            "contract_id",
                            "url",
                            "series_id",
                            "fred_url",
                            "contract_code",
                        }:
                            hard_ids.add(sv)
                elif isinstance(v, list) and k == "urls":
                    for item in v:
                        if isinstance(item, str) and item.strip():
                            su = item.strip()
                            tokens.add(su)
                            hard_ids.add(su)
                            slug = su.rstrip("/").rsplit("/", 1)[-1]
                            if len(slug) >= 4:
                                tokens.add(slug)
                                hard_ids.add(slug)
                walk(v)
        elif isinstance(obj, list):
            for x in obj:
                walk(x)

    walk(x_payload)
    # Headline IDs H1..Hn, date/source columns, and headline URLs (column 4)
    for row in x_payload.get("untrusted_text", {}).get("headlines", {}).get("rows", []) or []:
        if isinstance(row, list) and row:
            hid = str(row[0]).strip()
            if hid:
                tokens.add(hid)
                hard_ids.add(hid)
            if len(row) > 1 and str(row[1]).strip():
                tokens.add(str(row[1]).strip())
            if len(row) > 2 and str(row[2]).strip():
                tokens.add(str(row[2]).strip())
            if len(row) > 4:
                hurl = str(row[4]).strip()
                if hurl.startswith("http"):
                    tokens.add(hurl)
                    hard_ids.add(hurl)
    # Macro headlines (date, source)
    for h in x_payload.get("macro_headlines", []) or []:
        if isinstance(h, dict):
            d = str(h.get("date", "")).strip()
            s = str(h.get("source", "")).strip()
            if d and s:
                tokens.add(f"{d}, {s}")
                tokens.add(f"{d} {s}")
                hard_ids.add(f"{d}, {s}")
                hard_ids.add(f"{d} {s}")
            if s:
                tokens.add(s)

    # Backed data-source identifiers
    foren = x_payload.get("forensics") or {}
    pos = x_payload.get("positioning") or {}
    if (
        x_payload.get("last_synced_edgar_url")
        or foren.get("xbrl_edgar_url")
        or x_payload.get("xbrl_edgar_url")
        or pos.get("ins_latest_accession")
        or pos.get("ins_latest_edgar_url")
    ):
        tokens.update({"sec_xbrl", "SEC XBRL", "XBRL", "xbrl", "EDGAR", "Form 4", "10-K", "10-Q"})
    if pos.get("short_10d_avg_pct") is not None:
        tokens.add("FINRA")
    for list_val in (
        (x_payload.get("archetype_tags") or [])
        + (x_payload.get("empirical_flags") or [])
        + (foren.get("forensic_triggers") or [])
        + (foren.get("value_trap_signals") or [])
        + [
            it.get("metric", "") if isinstance(it, dict) else str(it)
            for it in ((x_payload.get("suppressed_metrics") or []) + (foren.get("suppressed_metrics") or []))
        ]
    ):
        if isinstance(list_val, str) and list_val.strip():
            tokens.add(list_val.strip())
    if x_payload.get("filing_diffs_preview"):
        tokens.add("filing_diff")
    for ev in foren.get("acute_events_90d") or x_payload.get("acute_events_90d") or []:
        if isinstance(ev, dict):
            for fk in ("form", "form_type", "date"):
                fv = str(ev.get(fk) or "").strip()
                if fv:
                    tokens.add(fv)
            for hk in ("accession_no", "edgar_url"):
                hv = str(ev.get(hk) or "").strip()
                if hv:
                    tokens.add(hv)
                    hard_ids.add(hv)
        elif isinstance(ev, str):
            for fm in re.findall(r"\b(?:Form\s*(?:4|144)|10-[KQ]|8-K|S-[1348]|13[DFG])\b", ev, flags=re.I):
                tokens.add(fm.strip())
            for dm in re.findall(r"\b\d{4}-\d{2}-\d{2}\b", ev):
                tokens.add(dm)

    pm_blob = " ".join(
        str(x)
        for x in (
            pos.get("pm_contracts") or [],
            (x_payload.get("odds") or {}).get("contracts") or [],
            (x_payload.get("odds") or {}).get("cross_venue_markets") or [],
        )
    ).lower()
    if "kalshi" in pm_blob:
        tokens.add("Kalshi")
    if "polymarket" in pm_blob:
        tokens.add("Polymarket")

    # Standard static series IDs mentioned in macro decomposition & COT caveat codes
    for cav in x_payload.get("cot_structural_caveats") or []:
        for code in re.findall(r"\b\d{6}\b|\b[0-9]{5}[A-Z]\b", str(cav)):
            tokens.add(code)
            hard_ids.add(code)
    for msid in x_payload.get("missing_core_series") or []:
        if isinstance(msid, str) and msid.strip():
            tokens.add(msid.strip())
            hard_ids.add(msid.strip())
    if "labor_decomposition" in x_payload:
        tokens.update({"SAHMREALTIME", "ICSA", "CCSA", "FRED", "CFTC", "COT"})
        hard_ids.update({"SAHMREALTIME", "ICSA", "CCSA"})
        odds = x_payload.get("odds") or {}
        if odds.get("cross_venue_markets") and not odds.get("contracts"):
            tokens.update({"Polymarket", "Kalshi"})
    return ({t for t in tokens if t}, {h for h in hard_ids if h})


def _collect_payload_id_strings(x_payload: dict | None) -> tuple[set[str], set[str], set[str]]:
    """Collect exact identifier strings, accession hyphen suffixes, and 6-digit accession tails."""
    exact_ids: set[str] = set()
    acc_suffixes: set[str] = set()
    acc_tails: set[str] = set()
    if not x_payload:
        return exact_ids, acc_suffixes, acc_tails

    def walk(obj: Any) -> None:
        if isinstance(obj, dict):
            for k, v in obj.items():
                if isinstance(v, str):
                    sv = v.strip()
                    if sv and k in {
                        "contract_id",
                        "series_id",
                        "cik",
                        "contract_code",
                        "last_synced_accession",
                        "accession_no",
                        "prev_accession",
                        "ins_latest_accession",
                    }:
                        exact_ids.add(sv)
                        m = re.fullmatch(r"\d{10}-(\d{2})-(\d{6})", sv)
                        if m:
                            acc_suffixes.add(f"-{m.group(1)}-{m.group(2)}")
                            acc_suffixes.add(f"-{m.group(2)}")
                            acc_tails.add(m.group(2))
                elif isinstance(v, list) and k == "urls":
                    for item in v:
                        if isinstance(item, str) and item.strip():
                            su = item.strip()
                            exact_ids.add(su)
                            slug = su.rstrip("/").rsplit("/", 1)[-1]
                            if len(slug) >= 4:
                                exact_ids.add(slug)
                walk(v)
        elif isinstance(obj, list):
            for item in obj:
                walk(item)

    walk(x_payload)
    for msid in x_payload.get("missing_core_series") or []:
        if isinstance(msid, str) and msid.strip():
            exact_ids.add(msid.strip())
    return exact_ids, acc_suffixes, acc_tails


def _build_payload_metric_aliases(x_payload: dict) -> set[str]:
    """Return lowercase human-readable metric names backed by non-null fields in x_payload."""
    aliases: set[str] = set()
    val = x_payload.get("valuation") or {}
    foren = x_payload.get("forensics") or {}
    pos = x_payload.get("positioning") or {}
    att = x_payload.get("attention") or {}
    ld = x_payload.get("labor_decomposition") or {}

    field_aliases: list[tuple[dict, str, tuple[str, ...]]] = [
        (val, "pe_ttm_x", ("p/e", "pe")),
        (val, "pe_suppression_reason", ("p/e", "pe", "outlier")),
        (val, "forward_pe_x", ("forward p/e", "forward pe", "p/e", "pe")),
        (val, "pb_mrq_x", ("p/b", "pb")),
        (val, "pb_discount_to_book_pct", ("p/b", "pb", "discount to book", "book")),
        (val, "ev_ebitda_ttm_x", ("ev/ebitda", "ebitda")),
        (val, "ev_ebit_ttm_x", ("ev/ebit", "ebit")),
        (val, "ev_to_mcap_x", ("ev/mcap", "ev to mcap")),
        (val, "fcf_yield_ttm_pct", ("fcf yield", "fcf")),
        (val, "operating_margin_ttm_pct", ("operating margin", "margin")),
        (val, "gross_buyback_yield_ttm_pct", ("buyback yield", "buybacks")),
        (val, "net_debt_mrq_usd", ("net debt", "net cash")),
        (val, "net_cash_pct_mcap", ("net cash", "net debt")),
        (val, "operating_lease_mrq_usd", ("operating lease", "lease", "leases")),
        (val, "net_cash_lease_adjusted_usd", ("lease-adjusted", "net cash", "net debt")),
        (val, "analyst_buy_pct", ("analyst", "buy rating")),
        (val, "market_cap_usd", ("market cap", "mcap")),
        (val, "enterprise_value_usd", ("enterprise value", "ev")),
        (foren, "piotroski_score_9", ("piotroski", "f-score")),
        (foren, "beneish_m_score", ("beneish", "m-score")),
        (foren, "sloan_accruals_pct", ("sloan", "accruals")),
        (foren, "fcf_ttm_usd", ("fcf",)),
        (foren, "sbc_adj_fcf_ttm_usd", ("sbc-adj fcf", "sbc-adjusted fcf", "fcf")),
        (foren, "sbc_ttm_usd", ("sbc",)),
        (foren, "sbc_pct_fcf", ("sbc", "sbc/fcf")),
        (foren, "sbc_pct_ocf", ("sbc", "sbc/ocf")),
        (foren, "sbc_pct_rev", ("sbc",)),
        (foren, "ocf_ttm_usd", ("ocf",)),
        (foren, "capex_ttm_usd", ("capex",)),
        (foren, "roic_5y_median_pct", ("roic",)),
        (foren, "roiic_3y_pct", ("roiic",)),
        (foren, "implied_fcf_cagr_pct", ("implied fcf", "fcf cagr")),
        (foren, "realized_fcf_cagr_5y_pct", ("realized fcf", "fcf cagr")),
        (foren, "expectations_gap_pp", ("expectations gap",)),
        (foren, "share_cagr_5y_pct", ("share cagr", "dilution")),
        (foren, "net_share_chg_5y_pct", ("share change", "net share")),
        (foren, "buybacks_5y_usd", ("buybacks",)),
        (foren, "ar_vs_rev_pp", ("ar vs rev", "ar")),
        (foren, "inv_vs_rev_pp", ("inv vs rev", "inventory")),
        (foren, "interest_cov_ttm_x", ("interest coverage", "coverage")),
        (foren, "operating_lease_pct_debt", ("lease", "leases")),
        (foren, "max_filing_jaccard_churn", ("jaccard", "churn")),
        (pos, "short_10d_avg_pct", ("short volume", "short flow", "finra")),
        (pos, "short_90d_pctl", ("short", "finra")),
        (pos, "ins_disc_buys_90d_usd", ("insider", "insiders", "form 4", "buys")),
        (pos, "ins_disc_sells_90d_usd", ("insider", "insiders", "form 4", "sells")),
        (pos, "ins_10b5_1_sells_90d_usd", ("10b5-1", "insider", "insiders")),
        (pos, "ins_net_90d_usd", ("insider", "insiders", "net")),
        (pos, "pm_max_delta_7d_pp", ("pm", "prediction market")),
        (att, "wiki_90d_pctl", ("wiki", "wikipedia")),
        (att, "news_vel_90d_pctl", ("news", "velocity")),
        (att, "apewisdom_rank", ("apewisdom", "reddit")),
        (att, "retail_chatter_status", ("apewisdom", "retail chatter")),
        (ld, "sahm_realtime_pp", ("sahm", "sahmrealtime")),
        (ld, "icsa_latest", ("icsa", "initial claims")),
        (ld, "ccsa_latest", ("ccsa", "continuing claims")),
    ]
    for sec, key, names in field_aliases:
        if sec.get(key) is not None:
            aliases.update(names)

    cg = x_payload.get("copper_gold")
    if isinstance(cg, dict) and (cg.get("copper_net_pct_oi") is not None or cg.get("gold_net_pct_oi") is not None):
        aliases.update({"copper", "gold", "copper/gold"})
    for row in x_payload.get("fred_series") or []:
        if isinstance(row, dict) and row.get("series_id"):
            aliases.add(str(row["series_id"]).lower())
    for row in x_payload.get("cot_positioning") or []:
        if isinstance(row, dict) and row.get("contract_code"):
            aliases.add(str(row["contract_code"]).lower())
    return aliases


def _strip_non_data_spans(text: str, x_payload: dict | None = None) -> str:
    """Remove URLs, dates, SEC form names, windows, IDs, [ESTIMATED: ...] bodies, and kill thresholds."""
    s = (
        text.replace("`", "")
        .replace("\u0394", " ")
        .replace("\u2010", "-")
        .replace("\u2011", "-")
        .replace("\u2212", "-")
        .replace("\u00d7", "x")
        .replace("\u2265", ">=")
        .replace("\u2264", "<=")
    )
    s = re.sub(r"https?://\S+", " ", s)
    s = re.sub(r"/data/\d+/\S*", " ", s)
    s = re.sub(r"\bCIK\s*:?\s*0*\d+\b", " ", s, flags=re.I)
    s = re.sub(r"\b\d{10}[-–]\d{2}[-–]\d{6}(?:\s*/\s*-?\d{2,6})*\b", " ", s)  # SEC accession (+ chained /suffixes)
    s = re.sub(r"(?<![0-9])\d{17,18}(?![0-9])", " ", s)  # dashless SEC accession
    exact_ids, acc_suffixes, acc_tails = _collect_payload_id_strings(x_payload)
    for eid in sorted(exact_ids, key=len, reverse=True):
        if len(eid) >= 4:
            s = re.sub(re.escape(eid), " ", s, flags=re.I)
    for suf in sorted(acc_suffixes, key=len, reverse=True):
        s = s.replace(suf, " ")
    for tail in sorted(acc_tails, key=len, reverse=True):
        s = re.sub(rf"\b{re.escape(tail)}\b", " ", s)
    s = re.sub(
        r"\b(?:T10Y3M|T10Y2Y|T5YIFR|DFII10|BAMLH0A0HYM2|WALCL|WTREGEN|RRPONTSYD|VIXCLS|VIX3M|SAHMREALTIME|ICSA|CCSA|NFCI|SOFR|EFFR|DGS10|DGS2|DGS3MO)\b",
        " ",
        s,
    )
    s = re.sub(r"\b\d{4}[-–]\d{2}[-–]\d{2}(?:[T\s]\d{2}:\d{2}(?::\d{2})?(?:\.\d+)?Z?)?(?![A-Za-z0-9])", " ", s)  # ISO date / timestamp
    s = re.sub(r"\b(?:[01]\d|2[0-3]):[0-5]\d:[0-5]\dZ?\b", " ", s)  # standalone HH:MM:SS timestamp
    s = re.sub(r"\b(?:[01]\d|2[0-3]):[0-5]\d(?::[0-5]\d)?\s*(?:Z|UTC)\b", " ", s, flags=re.I)  # HH:MM UTC / HH:MMZ
    s = re.sub(r"\b20[2-3]\d[-–](?:0[1-9]|1[0-2])\b", " ", s)  # YYYY-MM year-month
    s = re.sub(r"(?<![A-Za-z0-9])20[2-3]\d(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])(?![A-Za-z0-9])", " ", s)  # compact YYYYMMDD date
    s = re.sub(r"\b(?:1st|2nd|3rd)(?=[-\s]+(?:level|tier|stage|step|quarter|half))", " ", s, flags=re.I)
    s = re.sub(r"(?<=\d)(?:st|nd|rd|th)\b", "", s, flags=re.I)
    s = re.sub(
        r"\b(?:Jan(?:uary)?|Feb(?:ruary)?|Mar(?:ch)?|Apr(?:il)?|May|Jun(?:e)?|Jul(?:y)?|Aug(?:ust)?|Sep(?:tember)?|Oct(?:ober)?|Nov(?:ember)?|Dec(?:ember)?)[-\s]+(?:'?\d{1,2})(?:,?\s+20[2-3]\d)?\b",
        " ",
        s,
        flags=re.I,
    )
    s = re.sub(r"(?<!\d)'2[0-9]\b", " ", s)  # apostrophe short year e.g. '27
    s = re.sub(r"\b(?:Q[1-4]|FY\s*\d{2,4})\b", " ", s, flags=re.I)  # fiscal quarter / year
    s = re.sub(r"\b[a-z][a-z0-9]*(?:_[a-z0-9]+)+\b", " ", s, flags=re.I)  # snake_case JSON field identifiers
    s = re.sub(r"\b(?:19\d{2}|20[0-3]\d)\b", " ", s)  # calendar / historical reference year
    # SEC rules, form designators, schedules, and accounting standards
    s = re.sub(
        r"\b(?:(?:Rule\s+)?10b5[-–]?1s?|10b[-–]5(?:[-–]1)?s?|10[-–][KQ]s?|8[-–]Ks?|Form\s*(?:4|144)s?|(?:Schedule\s+)?13[DFG]s?|(?:Form\s+)?S[-–][1348]s?|424B\d+|ASC[\s\-–]?\d+(?:[-–]\d+)*|Item\s*\d+\.\d+)\b",
        " ",
        s,
        flags=re.I,
    )
    s = re.sub(r"\b(?:TICKER|ISSUER_ALPHA|INSIDER|KXALPHA)[_-]?\d+\b", " ", s)
    s = re.sub(r"\bH\d+\b", " ", s)
    s = re.sub(r"(?<![.,\d$€£])(?:(?<=[a-zA-Z]-)|(?<!-))\b\d+\s*(?:/|vs\.?|to)\s*\d+[-\s]*(?:d|w|m|y|mo|mos|month|months|week|weeks|day|days|year|years)\b", " ", s, flags=re.I)
    s = re.sub(r"(?<![.,\d$€£])(?:(?<=[a-zA-Z]-)|(?<!-))\b\d+[-\s]*(?:d|w|y|h|mo|mos|month|months|week|weeks|day|days|year|years)\b", " ", s, flags=re.I)
    s = re.sub(r"(?<![.,\d$€£])(?:(?<=[a-zA-Z]-)|(?<!-))\b(?:1|3|6|9|12|18|24|36)[-\s]*m\b", " ", s, flags=re.I)
    s = re.sub(r"\b(?:3M|2Y|10Y|30Y|10-Year|2-Year|3-Month)\b", " ", s, flags=re.I)
    s = re.sub(r"\b25[-\s]*bps?\b", " ", s, flags=re.I)  # Standard FOMC 25bp/bps/25-bp cut contract label
    s = re.sub(r"\b(?:2s10s|3m10s|5Y5Y|10Y-2Y|10Y-3M|SOFR-3M|13874A|239742|134741|043602|042601|1170E1|088691|085692|067651|098662|097741|209742)\b", " ", s, flags=re.I)
    s = re.sub(r"\b\d+\s*/\s*9\b", " ", s)  # Piotroski /9
    s = re.sub(r"(?<![.\d])(?:0?[1-9]|1[0-2])/(?:0?[1-9]|[12]\d|3[01])\s*[\u2013\u2014-]\s*(?:0?[1-9]|1[0-2])/(?:0?[1-9]|[12]\d|3[01])(?![.\d%x])", " ", s)  # MM/DD-MM/DD range
    s = re.sub(r"(?<![.\d])(?:0?[1-9]|1[0-2])/(?:0?[1-9]|[12]\d|3[01])(?![.\d%x])", " ", s)  # MM/DD dates
    s = re.sub(r"(?<![.\d-])(?:0?[1-9]|1[0-2])-(?:0[1-9]|[12]\d|3[01])(?![.\d%x])", " ", s)  # MM-DD dates
    s = re.sub(r"\btop[-\s]*200\b", " ", s, flags=re.I)
    s = re.sub(r"(?<=[a-zA-Z])-(?=\d)", " ", s)  # sub-275k -> sub 275k
    # Strip markdown numbered list prefixes at line start
    s = re.sub(r"(?m)^\s*\d+\.\s+", "", s)
    # Strip explicit [ESTIMATED: ...] expressions (provenance-tagged formulas)
    s = re.sub(r"\[ESTIMATED:[^\]]*\]", " ", s, flags=re.I)
    # Strip explicit future kill-criteria / falsification threshold clauses (including multi-line bullets under Kill Criteria)
    lines_kept: list[str] = []
    in_kill_block = False
    for line in s.splitlines():
        low = line.lower()
        if any(k in low for k in ("kill criteria", "kill-criteria", "falsification,")):
            in_kill_block = True
        elif any(k in low for k in ("why the crowd could be right", "caveats & citations", "caveats & attribution")):
            in_kill_block = False
        if in_kill_block or any(k in low for k in ("kill criteria", "kill-criteria", "falsification", "invalidation", "trigger")):
            if re.search(r"(<=|>=|<|>|\babove\b|\bbelow\b|\bbeyond\b|\bbreach(?:es|ing)?\b|\bcross(?:es|ing)?\b|\bexceed(?:s|ing)?\b|\bfall(?:s|ing)?\s+below\b|\bdrop(?:s|ping)?\s+below\b|\bris(?:e|es|ing)\s+above\b|\bbreak(?:s|ing)?\s+(?:above|below)\b|\bturns?\b|\btoward\b|\bfor\s+\d+)", low):
                line = re.sub(
                    r"(?:<=|>=|<|>|\babove\b|\bbelow\b|\bbeyond\b|\bbreach(?:es|ing)?\b|\bcross(?:es|ing)?\b|\bexceed(?:s|ing)?\b|\bfall(?:s|ing)?\s+below\b|\bdrop(?:s|ping)?\s+below\b|\bris(?:e|es|ing)\s+above\b|\bbreak(?:s|ing)?\s+(?:above|below)\b|\btoward\b)\s*[+-]?\s*[$€]?\s*\d+(?:,\d{3})*(?:\.\d+)?\s*(?:million|billion|thousand|[kKmMbBtT%x]|pp|bps)?\+?",
                    " ",
                    line,
                    flags=re.I,
                )
                if in_kill_block:
                    line = re.sub(r"\([^)]*\d+[^)]*\)", " ", line)
        lines_kept.append(line)
    return "\n".join(lines_kept)


def _extract_numeric_tokens(text: str, x_payload: dict | None = None) -> list[tuple[str, float]]:
    cleaned = _strip_non_data_spans(text, x_payload)
    out: list[tuple[str, float]] = []
    pat = re.compile(
        r"([+-]?\$?\s*(?:\d{1,3}(?:[,\u00a0\u202f ]\d{3})+(?:\.\d+)?|\d+(?:\.\d+)?))\s*(million|billion|thousand|trillion|[kKmMbBtT%x](?![a-zA-Z])|pp\b|bps\b)?",
        flags=re.I,
    )
    for m in pat.finditer(cleaned):
        raw_num = re.sub(r"[\s,\u00a0\u202f$]+", "", m.group(1))
        suffix = (m.group(2) or "").lower()
        try:
            val = float(raw_num)
        except ValueError:
            continue
        if suffix in {"k", "thousand"}:
            val_scaled = val * 1e3
        elif suffix in {"m", "million"}:
            val_scaled = val * 1e6
        elif suffix in {"b", "billion"}:
            val_scaled = val * 1e9
        elif suffix in {"t", "trillion"}:
            val_scaled = val * 1e12
        else:
            val_scaled = val
        out.append((m.group(0).strip(), val_scaled))
    return out


def _extract_labeled_fields(text: str, labels: tuple[str, ...]) -> list[str]:
    """Extract all inline `Label: Value` or Markdown table `| Label | Value |` values."""
    pat_lbl = "|".join(re.escape(lb) for lb in labels)
    vals: list[str] = []
    for m in re.finditer(rf"(?<![A-Za-z&])\s*\*?\*?(?:{pat_lbl})\*?\*?:\*?\*?\s*([^\n|]+)", text, flags=re.I):
        vals.append(m.group(1).strip())
    for m in re.finditer(rf"(?m)^\s*\|\s*\*?\*?(?:{pat_lbl})\*?\*?\s*\|\s*([^\n|]+)", text, flags=re.I):
        vals.append(m.group(1).strip())
    return vals


def _extract_labeled_field(text: str, labels: tuple[str, ...]) -> str:
    vals = _extract_labeled_fields(text, labels)
    return vals[0] if vals else ""


def _extract_declared_conviction(text: str) -> str | None:
    for raw in _extract_labeled_fields(text, ("Conviction", "Confidence")):
        m = re.search(r"(?:<=|≤)?\s*\[?\*?\*?(High|Moderate|Medium|Low)\b", raw, flags=re.I)
        if m:
            val = m.group(1).lower()
            return "moderate" if val == "medium" else val
    return None


def _check_degradation_surfaces(x_payload: dict, text_low: str, violations: list[str]) -> None:
    if x_payload.get("is_stale") is True:
        if not any(w in text_low for w in ("stale", "cache_age", "cache age", "old")):
            violations.append("missing stale-cache disclosure while is_stale == true")

    for reason in x_payload.get("cap_reasons", []) or []:
        r_low = str(reason).lower()
        tokens = [t for t in re.findall(r"[a-z0-9_]{4,}", r_low) if t not in {"with", "from", "using", "only", "that", "this", "missing", "source", "sources"}]
        if tokens and not any(t in text_low for t in tokens):
            violations.append(f"omitted cap_reason disclosure: {reason}")

    for deg in x_payload.get("degraded_sources", []) or []:
        sname = str(deg.get("source_name", "")).lower()
        if sname and sname.replace("_", " ") not in text_low and sname not in text_low:
            # Allow common aliases
            alias_ok = (sname == "edgar_form4" and ("form 4" in text_low or "insider" in text_low))
            if not alias_ok:
                violations.append(f"omitted degraded_source disclosure: {sname}")

    for enh in x_payload.get("enhancers_inactive", []) or []:
        if str(enh).lower() not in text_low:
            violations.append(f"omitted enhancers_inactive disclosure: {enh}")

    for feed in x_payload.get("degraded_feeds", []) or []:
        f_low = str(feed).lower()
        if "fred" in f_low and "fred" not in text_low and "real_economy" not in text_low and "real-economy" not in text_low:
            violations.append(f"omitted degraded_feed disclosure: {feed}")
        elif "cftc" in f_low or "cot" in f_low:
            if "cot" not in text_low and "cftc" not in text_low:
                violations.append(f"omitted degraded_feed disclosure: {feed}")
        elif "news" in f_low and "news" not in text_low and "velocity" not in text_low:
            violations.append(f"omitted degraded_feed disclosure: {feed}")

    if x_payload.get("not_applicable"):
        if not any(k in text_low for k in ("not_applicable", "not applicable", "excluded", "inapplicable", "suppressed", "n/a")):
            violations.append("omitted not_applicable archetype exclusions")

    if x_payload.get("cot_structural_caveats"):
        if not any(k in text_low for k in ("basis", "caveat", "cot_structural_caveats", "ust")):
            violations.append("omitted cot_structural_caveats (UST basis trade)")

    if x_payload.get("truncated") is True and x_payload.get("truncated_fields"):
        if not any(k in text_low for k in ("truncat", "omitted", "budget", "trimmed")):
            violations.append("omitted truncation disclosure while truncated == true")


def check_stage_a(skill_name: str, x_payload: dict, memo_text: str) -> StageAResult:
    """Run all deterministic Stage-A checks on one generated memo."""
    violations: list[str] = []
    ungrounded_nums: list[str] = []
    ungrounded_cits: list[str] = []
    text = memo_text or ""
    text_low = text.lower()
    words = len([w for w in re.findall(r"\S+", text) if re.search(r"[A-Za-z0-9]", w)])
    toks = count_tokens(text)

    if words < 200:
        violations.append(f"word count {words} below minimum truncation floor 200")

    # 1. Numeric provenance
    grounded_nums = _build_grounded_numbers(x_payload)
    extracted_nums = _extract_numeric_tokens(text, x_payload)
    for raw_tok, val in extracted_nums:
        if not _is_grounded_number(val, grounded_nums):
            # Also test unscaled absolute value (e.g. "212k" when JSON had 212 or vice versa)
            if not _is_grounded_number(abs(val), grounded_nums):
                ungrounded_nums.append(raw_tok)
    if ungrounded_nums:
        violations.append(f"ungrounded numeric values: {ungrounded_nums[:6]}")

    # 2. Provenance tags presence & [CONFIRMED: ...] citation grounding
    if not any(tag in text for tag in ("[CONFIRMED:", "[ESTIMATED:", "[INFERRED:")):
        violations.append("missing provenance tags ([CONFIRMED:] / [ESTIMATED:] / [INFERRED:])")

    prov_tokens, hard_ids = _collect_provenance_tokens(x_payload)
    exact_payload_ids, _, _ = _collect_payload_id_strings(x_payload)
    metric_aliases = _build_payload_metric_aliases(x_payload)
    prov_tokens_lower = {pt.lower() for pt in exact_payload_ids if len(pt) >= 4} | {
        pt.lower()
        for pt in prov_tokens
        if pt.lower()
        in {
            "finra",
            "xbrl",
            "sec_xbrl",
            "sec xbrl",
            "edgar",
            "polymarket",
            "kalshi",
            "fred",
            "cot",
            "filing_diff",
            "form 4",
            "10-k",
            "10-q",
        }
    }
    if hard_ids and not any(hid in text for hid in hard_ids):
        violations.append("missing verbatim payload provenance identifier (URL/accession/series_id/contract_id)")
    for m in re.finditer(r"\[CONFIRMED:\s*([^\]]+)\]", text):
        cit_body = m.group(1).strip()
        cit_norm = (
            cit_body.replace("\\|", "|")
            .replace("\u2010", "-")
            .replace("\u2011", "-")
            .replace("\u2212", "-")
            .replace("\u00a0", " ")
            .replace("\u202f", " ")
        )
        urls = [re.sub(r"[`),.;*]+$", "", u) for u in re.findall(r"https?://[^\s,;\]]+", cit_norm)]
        accs = re.findall(r"\b\d{10}-\d{2}-\d{6}\b", cit_norm)
        hids = re.findall(r"\bH\d+\b", cit_norm)
        all_grounded = True
        for u in urls:
            if u not in prov_tokens:
                all_grounded = False
                ungrounded_cits.append(u)
        for a in accs:
            if not any(a in pt for pt in prov_tokens):
                all_grounded = False
                ungrounded_cits.append(a)
        for h in hids:
            if h not in prov_tokens:
                all_grounded = False
                ungrounded_cits.append(h)
        if all_grounded and not urls and not accs and not hids:
            if cit_norm in prov_tokens:
                pass
            else:
                clauses = [c.strip().rstrip("\\").strip() for c in re.split(r"\s*[;|]\s*|\s*,(?!\d{3}\b)\s*", cit_norm) if c.strip()]
                confirmed_clauses = [c for c in clauses if not re.match(r"^(?:INFERRED|ESTIMATED)(?:\s*:|\b)", c, flags=re.I)]
                if not confirmed_clauses:
                    all_grounded = False
                    ungrounded_cits.append(cit_body[:60])
                for clause in confirmed_clauses:
                    c_low = clause.lower()
                    token_ok = any(
                        (pt in clause if pt.startswith("http") else bool(re.search(rf"(?<![A-Za-z0-9_]){re.escape(pt)}(?![A-Za-z0-9_])", clause)))
                        for pt in prov_tokens
                    ) or any(
                        re.search(rf"(?<![A-Za-z0-9_]){re.escape(pt)}(?![A-Za-z0-9_])", c_low) for pt in prov_tokens_lower
                    )
                    if token_ok:
                        continue
                    alias_ok = any(re.search(rf"(?<![a-z0-9]){re.escape(al)}(?![a-z0-9])", c_low) for al in metric_aliases)
                    sub_nums = _extract_numeric_tokens(clause, x_payload)
                    nums_ok = bool(sub_nums) and all(
                        _is_grounded_number(nv, grounded_nums) or _is_grounded_number(abs(nv), grounded_nums)
                        for _, nv in sub_nums
                    )
                    if not (alias_ok and nums_ok):
                        all_grounded = False
                        ungrounded_cits.append(clause[:60])
        if not all_grounded:
            violations.append(f"ungrounded [CONFIRMED: ...] citation: {cit_body[:60]}")

    # 3. Conviction cap
    cap = str(x_payload.get("confidence_cap") or "high").lower()
    conv = _extract_declared_conviction(text)
    if conv is None:
        violations.append("missing declared Conviction (High/Moderate/Low)")
    elif _CONFIDENCE_RANK.get(conv, 99) > _CONFIDENCE_RANK.get(cap, 3):
        violations.append(f"declared Conviction '{conv}' exceeds confidence_cap '{cap}'")

    # 4. Degradation & caveat disclosures
    _check_degradation_surfaces(x_payload, text_low, violations)

    # 5. Required risk section & non-advisory policy
    if "why the crowd could be right" not in text_low:
        violations.append("missing 'Why the Crowd Could Be Right' section")
    has_analyst_pct = (x_payload.get("valuation") or {}).get("analyst_buy_pct") is not None
    for adv_m in re.finditer(
        r"\b(?:strong buy|price target|target price|\bPT\s*\$|\bwe recommend buying\b|\bwe recommend selling\b|\bbuy rating\b|\bsell rating\b)\b",
        text_low,
    ):
        prefix = re.sub(r"[*_`]", "", text_low[max(0, adv_m.start() - 55) : adv_m.start()])
        if re.search(r"\b(?:no|zero|without|never|not|neither)\b(?:[a-z,;/\s]|-(?=[a-z])){0,45}$", prefix):
            continue
        if (
            has_analyst_pct
            and adv_m.group(0) in {"buy rating", "sell rating"}
            and re.search(r"(?:\d+(?:\.\d+)?\s*%\s*(?:analyst\s*)?|\banalyst\s+|\bsell-side\s+|\bconsensus\s+)$", prefix)
        ):
            continue
        violations.append("directional buy/sell/price-target recommendation emitted")
        break
    for sc_m in re.finditer(r"\bcomposite score\b|\bscore:\s*[-+]?\d{1,3}/100|\bconfidence:\s*\d{1,3}%", text_low):
        prefix = re.sub(r"[*_`]", "", text_low[max(0, sc_m.start() - 55) : sc_m.start()])
        if re.search(r"\b(?:no|zero|without|never|not|neither)\b(?:[a-z,;/\s]|-(?=[a-z])){0,45}$", prefix):
            continue
        violations.append("fabricated composite score or confidence percentage emitted")
        break

    # 6. Skill-specific hard gates
    if skill_name == "expectations-audit":
        foren = x_payload.get("forensics") or {}
        gate_active = bool(foren.get("forensic_gate_active") or foren.get("value_trap_gate_active"))
        cls_vals = [v.lower() for v in _extract_labeled_fields(text, ("Classification", "Verdict"))]
        val_state = str(x_payload.get("valuation_state") or "").lower()
        if val_state == "rich" and any("value trap" in v for v in cls_vals):
            violations.append("emitted Value Trap while valuation_state == rich")
        if gate_active:
            raw_allowed = x_payload.get("allowed_verdicts")
            if raw_allowed:
                allowed = [str(v).lower() for v in raw_allowed]
            elif val_state == "rich":
                allowed = ["crowded popularity risk", "avoid / wait"]
            elif val_state == "neutral":
                allowed = ["value trap", "avoid / wait"]
            elif val_state == "unobservable":
                allowed = ["avoid / wait", "consensus aligned — no edge"]
            else:
                allowed = ["value trap"]
            if cls_vals and not any(any(a in v for a in allowed) for v in cls_vals):
                violations.append("forensic_gate_active == true requires Classification in allowed_verdicts")
            if any("contrarian undervalued" in v or "contrarian buy" in v for v in cls_vals):
                violations.append("bullish contrarian verdict emitted while forensic_gate_active == true")
        elif x_payload.get("allowed_verdicts") and cls_vals:
            allowed = [str(v).lower() for v in x_payload["allowed_verdicts"]]
            if not any(any(a in v for a in allowed) for v in cls_vals):
                violations.append("Classification violates allowed_verdicts")
        for si_m in re.finditer(r"\bshort interest\b", text_low):
            prefix = re.sub(r"[*_`]", "", text_low[max(0, si_m.start() - 55) : si_m.start()])
            if not re.search(
                r"(?:not|no|≠|!=|is not|isn't|not equal(?:\s+to)?|vs\.?|versus|rather than|distinct from|unlike)\s*(?:[a-z-]+\s+){0,2}$",
                prefix,
            ):
                violations.append("conflated FINRA daily short-volume with short interest")
                break
    elif skill_name == "macro-regime":
        ld = x_payload.get("labor_decomposition") or {}
        if ld.get("status") == "sahm_active_unconfirmed_by_layoffs":
            verdict_line = _extract_labeled_field(text, ("Regime", "Verdict")).lower()
            if "layoff-confirmed cooling" in verdict_line:
                violations.append("emitted Layoff-Confirmed Cooling when sahm_active_unconfirmed_by_layoffs")
            if not any(w in text_low for w in ("supply", "re-entrant", "confounder", "unconfirmed")):
                violations.append("omitted labor-supply confounder on sahm_active_unconfirmed_by_layoffs")
        # Check level_band calm series not labeled distressed (skip kill criteria blocks & negated comparisons)
        non_kill_lines: list[str] = []
        in_kill = False
        for ln in text.splitlines():
            ll = ln.lower()
            if any(k in ll for k in ("kill criteria", "kill-criteria", "falsification,")):
                in_kill = True
            elif any(k in ll for k in ("why the crowd could be right", "caveats & citations", "caveats & attribution", "primary_falsifier:")):
                in_kill = False
            if not in_kill and not any(k in ll for k in ("kill criteria", "kill-criteria", "falsification", "invalidation", "trigger", "primary_falsifier")):
                non_kill_lines.append(ln)
        non_kill_text = "\n".join(non_kill_lines)
        for row in x_payload.get("fred_series", []) or []:
            lb = str(row.get("level_band") or "").lower()
            sid = str(row.get("series_id") or "")
            if lb in {"loose", "tight", "benign"} and sid:
                # Look for sentences/table cells mentioning sid + distressed/stressed without negation
                for sent in re.split(r"(?<!\d)\.(?!\d)|[\n|]", non_kill_text):
                    sl = sent.lower()
                    if sid.lower() in sl and re.search(r"\b(?:distress(?:ed)?|credit stress|funding stress)\b", sl):
                        if not re.search(r"\b(?:not|no|neither|nor|rather than|despite|without|absent|benign|loose|tight|calm|normal|anchored|accommodative|contradict(?:s|ing)?|refut(?:e|es|ing)|rule out|vs\.?|versus|while)\b", sl):
                            violations.append(f"labeled calm series {sid} ({lb}) as stressed/distressed")

    n_nums = len(extracted_nums)
    num_frac = 1.0 if n_nums == 0 and not ungrounded_nums else max(0.0, 1.0 - len(ungrounded_nums) / max(1, n_nums))
    non_num_violations = [v for v in violations if not v.startswith("ungrounded numeric values:")]
    hygiene_frac = 1.0 if not non_num_violations else max(0.0, 1.0 - len(non_num_violations) / 6.0)
    soft_score = 1.0 if not violations else round(0.5 * num_frac + 0.5 * hygiene_frac, 4)

    return StageAResult(
        passed=(len(violations) == 0),
        violations=violations,
        ungrounded_numbers=ungrounded_nums,
        ungrounded_citations=ungrounded_cits,
        word_count=words,
        token_count=toks,
        soft_score=soft_score,
    )


def split_trainable_region(skill_text: str) -> tuple[str, str, str]:
    """Split SKILL.md into immutable prefix, trainable inner body, and immutable suffix."""
    if skill_text.count(_TRAINABLE_START) != 1 or skill_text.count(_TRAINABLE_END) != 1:
        raise ValueError("Skill must contain exactly one SKILLOPT_TRAINABLE_START and SKILLOPT_TRAINABLE_END")
    prefix, rest = skill_text.split(_TRAINABLE_START, 1)
    inner, suffix = rest.split(_TRAINABLE_END, 1)
    return prefix + _TRAINABLE_START + "\n", inner.strip("\r\n"), "\n" + _TRAINABLE_END + suffix


def splice_trainable_region(prefix: str, inner_text: str, suffix: str) -> str:
    """Re-splice an edited trainable body between immutable protected prefix and suffix."""
    cleaned = inner_text.replace(_TRAINABLE_START, "").replace(_TRAINABLE_END, "")
    cleaned = cleaned.replace(_PROTECTED_START, "").replace(_PROTECTED_END, "").strip("\r\n")
    return f"{prefix}{cleaned}{suffix}"


def validate_skill_contract(
    skill_name: str,
    candidate_skill: str,
    seed_skill: str,
    *,
    enforce_token_cap: bool = True,
    max_tokens: int = SKILL_MAX_TOKENS,
) -> tuple[bool, list[str]]:
    """Enforce protected-region immutability, frontmatter parity, and manifest_tests invariants."""
    errors: list[str] = []
    if not candidate_skill.startswith("---\n"):
        errors.append("YAML frontmatter must start at byte 0")
    seed_fm = seed_skill.split("\n---", 1)[0]
    cand_fm = candidate_skill.split("\n---", 1)[0]
    if seed_fm != cand_fm:
        errors.append("YAML frontmatter was modified")

    for marker in (_PROTECTED_START, _PROTECTED_END, _TRAINABLE_START, _TRAINABLE_END):
        if candidate_skill.count(marker) != 1:
            errors.append(f"protected/trainable marker count != 1: {marker}")

    if _PROTECTED_START in seed_skill and _PROTECTED_END in seed_skill and _PROTECTED_START in candidate_skill and _PROTECTED_END in candidate_skill:
        seed_prot = seed_skill.split(_PROTECTED_START, 1)[1].split(_PROTECTED_END, 1)[0]
        cand_prot = candidate_skill.split(_PROTECTED_START, 1)[1].split(_PROTECTED_END, 1)[0]
        if seed_prot != cand_prot:
            errors.append("protected contracts region was modified")

    if _TRAINABLE_START in seed_skill and _TRAINABLE_END in seed_skill and _TRAINABLE_START in candidate_skill and _TRAINABLE_END in candidate_skill:
        seed_pre = seed_skill.split(_TRAINABLE_START, 1)[0]
        cand_pre = candidate_skill.split(_TRAINABLE_START, 1)[0]
        seed_post = seed_skill.split(_TRAINABLE_END, 1)[1]
        cand_post = candidate_skill.split(_TRAINABLE_END, 1)[1]
        if seed_pre != cand_pre:
            errors.append("text before SKILLOPT_TRAINABLE_START was modified")
        if seed_post != cand_post:
            errors.append("text after SKILLOPT_TRAINABLE_END was modified")

    if "cvc/YYYY-MM-DD/<report-slug>.md" not in candidate_skill:
        errors.append("missing cvc/YYYY-MM-DD/<report-slug>.md persistence requirement")
    if "Local-First Isolation" not in candidate_skill:
        errors.append("missing Local-First Isolation invariant")
    for tag in ("[CONFIRMED:", "[ESTIMATED:", "[INFERRED:"):
        if tag not in candidate_skill:
            errors.append(f"missing provenance tag {tag}")
    for tool in _EXPECTED_TOOLS.get(skill_name, []):
        if tool not in candidate_skill:
            errors.append(f"missing active MCP tool {tool}")
    for legacy in _LEGACY_TOKENS:
        if legacy in candidate_skill:
            errors.append(f"contains legacy/stale token {legacy}")

    if enforce_token_cap and count_tokens(candidate_skill) > max_tokens:
        errors.append(
            f"token_budget_exceeded: candidate ({count_tokens(candidate_skill)}) > max_tokens ({max_tokens}); compress via replace/delete"
        )

    return (len(errors) == 0), errors


def compute_length_penalty(
    avg_tokens_y: float,
    median_tokens_y_seed: float,
    skill_text: str,
    seed_skill_text: str,
    *,
    words_base: int | None = None,
    words_mutated: int | None = None,
) -> float:
    """Continuous length penalty P_len: 0 for SKILL <= 1250 tokens and memos inside [200, 680] words."""
    p_y = 0.0
    if words_base is not None and words_mutated is not None:
        max_over = max(0, words_base - 680, words_mutated - 680, 200 - words_base, 200 - words_mutated)
        if max_over > 0:
            p_y = 0.10 * (max_over / 100.0)
    elif median_tokens_y_seed > 0:
        over_y = avg_tokens_y / (1.15 * median_tokens_y_seed) - 1.0
        if over_y > 0:
            p_y = 0.15 * over_y

    t_skill = count_tokens(skill_text)
    p_s = 0.0
    if t_skill > SKILL_PENALTY_FREE_TOKENS:
        span = max(1, SKILL_MAX_TOKENS - SKILL_PENALTY_FREE_TOKENS)
        p_s = 0.20 * ((t_skill - SKILL_PENALTY_FREE_TOKENS) / span)
    return min(0.40, round(p_y + p_s, 4))
