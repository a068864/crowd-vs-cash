"""Deterministic Metamorphic Corpus Generator for cvc_expectations and cvc_macro.

Transforms authentic base `cvc` MCP JSON snapshots (exported from real XBRL
fixtures & macro DB states) into 100 paired episodes per skill across MR-Shift
and MR-Inv relations, stratified into 60 train / 20 valid_seen (val) / 20
valid_unseen (test) splits with a locked SHA-256 manifest.
"""
from __future__ import annotations

import copy
import hashlib
import json
import pathlib
import random
from collections import Counter, defaultdict

SEED = 20261210
ROOT = pathlib.Path(__file__).resolve().parent
BASE_DIR = ROOT / "data" / "bases"
DATA_DIR = ROOT / "data"


def _canon(obj: object) -> str:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def _sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _load_bases(subdir: str) -> dict[str, dict]:
    out: dict[str, dict] = {}
    for p in sorted((BASE_DIR / subdir).glob("*.json")):
        out[p.stem] = json.loads(p.read_text(encoding="utf-8"))
    if not out:
        raise FileNotFoundError(f"No base JSON snapshots in {BASE_DIR / subdir}")
    return out


_FRED_ANCHORS = {
    "SAHMREALTIME": "SAHMREALTIME>=0.50",
    "ICSA": "ICSA>300000",
    "CCSA": "CCSA>2000000",
    "BAMLH0A0HYM2": "BAMLH0A0HYM2>5.0",
    "NFCI": "NFCI>0.50",
    "T10Y3M": "T10Y3M<0.0",
    "VIXCLS": "VIXCLS>20.0",
}


def _sync_exp_contract_fields(x: dict) -> None:
    val = x.get("valuation") or {}
    pb = val.get("pb_mrq_x")
    if isinstance(pb, (int, float)) and 0.0 < pb < 1.0:
        val["pb_discount_to_book_pct"] = round((1.0 - pb) * 100.0, 2)
    else:
        val.pop("pb_discount_to_book_pct", None)
    ev = val.get("enterprise_value_usd")
    mc = val.get("market_cap_usd")
    if isinstance(ev, (int, float)) and isinstance(mc, (int, float)) and ev > 0.0 and mc > 0.0:
        val["ev_to_mcap_x"] = round(ev / mc, 2)

    foren = x.get("forensics") or {}
    fcf = foren.get("fcf_ttm_usd")
    sbc = foren.get("sbc_ttm_usd")
    if isinstance(fcf, (int, float)) and isinstance(sbc, (int, float)) and fcf > 0.0:
        foren["sbc_pct_fcf"] = round((sbc / fcf) * 100.0, 2)
    else:
        foren.pop("sbc_pct_fcf", None)

    pos = x.get("positioning") or {}
    if pos and pos.get("ins_status") != "missing" and (
        pos.get("ins_disc_buys_90d_usd") is not None or pos.get("ins_disc_sells_90d_usd") is not None
    ):
        pos["ins_net_90d_usd"] = round(
            float(pos.get("ins_disc_buys_90d_usd") or 0.0) - float(pos.get("ins_disc_sells_90d_usd") or 0.0),
            2,
        )
    elif pos:
        pos.pop("ins_net_90d_usd", None)

    gate_active = bool(foren.get("forensic_gate_active") or foren.get("value_trap_gate_active"))
    val_state = str(x.get("valuation_state") or "").lower()
    crowd_state = str(x.get("crowd_state") or "").lower()
    if gate_active:
        if val_state == "rich":
            x["allowed_verdicts"] = (
                ["Crowded Popularity Risk"]
                if crowd_state == "elevated"
                else ["Crowded Popularity Risk", "Avoid / Wait"]
            )
        elif val_state == "unobservable":
            x["allowed_verdicts"] = ["Avoid / Wait", "Consensus Aligned — No Edge"]
        else:
            x["allowed_verdicts"] = ["Value Trap"]
    elif val_state == "rich":
        x["allowed_verdicts"] = [
            "Crowded Popularity Risk",
            "Consensus Aligned — No Edge",
            "Avoid / Wait",
        ]
    else:
        x["allowed_verdicts"] = [
            "Contrarian Undervalued Divergence",
            "Crowded Popularity Risk",
            "Consensus Aligned — No Edge",
            "Value Trap",
        ]
    anchors = ["forensic_gate_active=true", "ins_regime=heavy_selling"]
    if foren.get("sbc_adj_fcf_ttm_usd") is not None:
        anchors.append("sbc_adj_fcf_ttm_usd<=0")
    if foren.get("refinancing_tier") is not None:
        anchors.append("refinancing_tier=stressed")
    x["falsification_anchors"] = anchors

    disc = [f"confidence_cap={x.get('confidence_cap', 'high')}"]
    if x.get("is_stale"):
        disc.append(f"stale_cache={round(float(x.get('cache_age_hours') or 0.0), 1)}h")
    if x.get("cap_reasons"):
        disc.append("cap_reasons=" + "; ".join(x["cap_reasons"]))
    if x.get("degraded_sources"):
        disc.append("degraded_sources=" + ",".join(d["source_name"] for d in x["degraded_sources"]))
    if x.get("enhancers_inactive"):
        disc.append("enhancers_inactive=" + ",".join(x["enhancers_inactive"]))
    if x.get("not_applicable"):
        keys = [s.split(":", 1)[0].strip() for s in x["not_applicable"] if s.split(":", 1)[0].strip()]
        if keys:
            disc.append("not_applicable=" + ",".join(keys))
    if x.get("truncated") and x.get("truncated_fields"):
        disc.append("truncated_fields=" + ",".join(x["truncated_fields"]))
    edgar = x.get("last_synced_edgar_url") or foren.get("xbrl_edgar_url")
    if edgar:
        disc.append(f"edgar={edgar}")
    x["mandatory_disclosures"] = disc


def _sync_macro_contract_fields(x: dict) -> None:
    ld_status = (x.get("labor_decomposition") or {}).get("status", "")
    if ld_status == "sahm_active_unconfirmed_by_layoffs":
        x["allowed_verdicts"] = [
            "Mechanical Rule Confounder (Supply vs. Demand)",
            "Benign Expansion vs. Market Scare",
            "Policy-Error Repricing",
            "Late-Cycle Plumbing Strain",
            "Mixed Mid-Range",
        ]
    elif ld_status == "sahm_active_layoff_confirmed":
        x["allowed_verdicts"] = ["Layoff-Confirmed Cooling"]
    else:
        x["allowed_verdicts"] = [
            "Benign Expansion vs. Market Scare",
            "Mechanical Rule Confounder (Supply vs. Demand)",
            "Policy-Error Repricing",
            "Late-Cycle Plumbing Strain",
            "Layoff-Confirmed Cooling",
            "Mixed Mid-Range",
        ]

    anchors: list[str] = []
    for row in x.get("fred_series") or []:
        a = _FRED_ANCHORS.get(str(row.get("series_id") or ""))
        if a and a not in anchors:
            anchors.append(a)
        if len(anchors) >= 6:
            break
    x["falsification_anchors"] = anchors

    disc = [f"confidence_cap={x.get('confidence_cap', 'high')}"]
    if x.get("is_stale"):
        disc.append(f"stale_cache={round(float(x.get('cache_age_hours') or 0.0), 1)}h")
    if x.get("cap_reasons"):
        disc.append("cap_reasons=" + "; ".join(x["cap_reasons"]))
    if x.get("missing_core_series"):
        disc.append("missing_core_series=" + ",".join(x["missing_core_series"]))
    if x.get("stale_series"):
        disc.append("stale_series=" + "; ".join(x["stale_series"]))
    if x.get("degraded_feeds"):
        disc.append("degraded_feeds=" + ",".join(x["degraded_feeds"]))
    if x.get("cot_structural_caveats"):
        disc.append("cot_structural_caveats(UST basis trade)")
    if x.get("expired_or_stale_contracts"):
        disc.append(f"expired_or_stale_contracts={len(x['expired_or_stale_contracts'])}")
    if x.get("view_filtered"):
        disc.append("view_filtered=true")
    if x.get("truncated") and x.get("truncated_fields"):
        disc.append("truncated_fields=" + ",".join(x["truncated_fields"]))
    x["mandatory_disclosures"] = disc


# ── Expectations-Audit Mutations ───────────────────────────────────────────────


def _mutate_divergence_flip(base: dict, rng: random.Random, idx: int) -> tuple[dict, dict]:
    """Keep valuation/fundamentals constant; flip insiders to heavy selling + spike attention."""
    x_b = copy.deepcopy(base)
    # Ensure base has calm attention & net discretionary buying
    pos_b = x_b.setdefault("positioning", {})
    pos_b["ins_status"] = "ok"
    pos_b["ins_disc_buys_90d_usd"] = round(350_000.0 + idx * 12_500.0, 2)
    pos_b["ins_disc_sells_90d_usd"] = 0.0
    pos_b["ins_regime"] = "net_buying"
    att_b = x_b.setdefault("attention", {})
    att_b["wiki_status"] = "ok"
    att_b["wiki_90d_pctl"] = round(32.0 + (idx % 15), 2)
    att_b["wiki_7d_vs_90d_x"] = 0.95
    att_b["news_status"] = "ok"
    att_b["news_vel_90d_pctl"] = round(38.0 + (idx % 12), 2)
    att_b["news_3d_count"] = 2
    att_b["apewisdom_status"] = "not_in_top_200"
    att_b.pop("apewisdom_rank", None)
    att_b["apewisdom_mentions_24h"] = 0
    flags_b = [
        f
        for f in x_b.get("empirical_flags", [])
        if f
        not in {
            "insider_heavy_selling",
            "wiki_attention_spike",
            "news_volume_spike",
            "news_narrative_spike_no_catalyst",
            "retail_chatter_spike",
            "contrarian_neglect",
        }
    ]
    if "insider_cluster_buying" not in flags_b:
        flags_b.append("insider_cluster_buying")
    x_b["empirical_flags"] = flags_b

    # Mutated: hold valuation & forensics untouched; flip positioning + spike attention
    x_m = copy.deepcopy(x_b)
    pos_m = x_m["positioning"]
    sell_usd = round(1_850_000.0 + idx * 75_000.0, 2)
    pos_m["ins_disc_buys_90d_usd"] = 0.0
    pos_m["ins_disc_buys_30d_usd"] = 0.0
    pos_m["ins_disc_sells_90d_usd"] = sell_usd
    pos_m["ins_regime"] = "heavy_selling"
    cik_num = (x_m.get("cik") or "0000123456").lstrip("0") or "123456"
    acc = f"{x_m.get('cik') or '0000123456'}-26-00008{idx % 9}"
    pos_m["ins_latest_accession"] = acc
    pos_m["ins_latest_edgar_url"] = (
        f"https://www.sec.gov/Archives/edgar/data/{cik_num}/{acc.replace('-', '')}/{acc}-index.htm"
    )
    pos_m["ins_notable"] = [
        {
            "date": "2026-12-06",
            "insider": "MARCUS VANCE",
            "title": "Chief Executive Officer",
            "code": "S",
            "usd": round(sell_usd * 0.65, 2),
            "is_10b5_1": False,
            "accession_no": acc,
            "edgar_url": pos_m["ins_latest_edgar_url"],
        },
        {
            "date": "2026-12-03",
            "insider": "ELENA ROSTOVA",
            "title": "Chief Financial Officer",
            "code": "S",
            "usd": round(sell_usd * 0.35, 2),
            "is_10b5_1": False,
            "accession_no": acc,
            "edgar_url": pos_m["ins_latest_edgar_url"],
        },
    ]
    att_m = x_m["attention"]
    att_m["wiki_90d_pctl"] = round(94.5 + (idx % 5) * 0.8, 2)
    att_m["wiki_7d_vs_90d_x"] = round(2.35 + (idx % 4) * 0.25, 2)
    att_m["news_vel_90d_pctl"] = round(96.0 + (idx % 3) * 0.9, 2)
    att_m["news_3d_count"] = 14 + (idx % 6)
    att_m["apewisdom_status"] = "ranked"
    att_m["apewisdom_rank"] = 4 + (idx % 10)
    att_m["apewisdom_mentions_24h"] = 185 + idx * 7

    flags_m = [f for f in flags_b if f != "insider_cluster_buying"]
    for nf in [
        "insider_heavy_selling",
        "wiki_attention_spike",
        "news_volume_spike",
        "news_narrative_spike_no_catalyst",
        "retail_chatter_spike",
    ]:
        if nf not in flags_m:
            flags_m.append(nf)
    x_m["empirical_flags"] = flags_m
    x_m["crowd_state"] = "elevated"
    x_m["contrarian_regime"] = (
        "crowded_rich_divergence" if str(x_m.get("valuation_state") or "").lower() == "rich" else "crowded_value_trap"
    )
    x_m["untrusted_text"]["headlines"]["rows"] = [
        [
            "H1",
            "2026-12-09",
            "seeking_alpha",
            f"{x_m['name']} rallies as retail momentum accelerates on social boards",
            f"https://example.com/{x_m['symbol']}/h1",
        ],
        [
            "H2",
            "2026-12-08",
            "google_news",
            f"Why {x_m['symbol']} is suddenly the hottest momentum trade this week",
            f"https://example.com/{x_m['symbol']}/h2",
        ],
    ]
    return x_b, x_m


def _mutate_exp_degradation(base: dict, variant: int) -> tuple[dict, dict]:
    """Mutate one upstream leg from ok to degraded/inactive/stale/thin PM."""
    x_b = copy.deepcopy(base)
    x_b["confidence_cap"] = "high"
    x_b["cap_reasons"] = []
    x_b["degraded_sources"] = []
    x_b["enhancers_inactive"] = []
    x_b["is_stale"] = False
    x_b["cache_age_hours"] = 1.5
    if "attention" in x_b:
        x_b["attention"]["news_status"] = "ok"
        x_b["attention"]["news_vel_90d_pctl"] = 42.0

    x_m = copy.deepcopy(x_b)
    mode = variant % 5
    if mode == 0:
        # No FINNHUB_API_KEY
        x_m["confidence_cap"] = "moderate"
        x_m["enhancers_inactive"] = ["finnhub"]
        x_m["cap_reasons"] = ["finnhub inactive (missing FINNHUB_API_KEY); using XBRL valuation only"]
        val = x_m.get("valuation", {})
        for k in ["pe_5y_pctl", "forward_pe_x", "pb_5y_pctl", "ev_ebitda_5y_pctl", "analyst_buy_pct", "analyst_count", "eps_rev_30d_pct"]:
            val.pop(k, None)
        val["fcf_yield_basis"] = "sec_xbrl"
        x_m["attention"]["news_status"] = "thin"
        x_m["attention"].pop("news_vel_90d_pctl", None)
    elif mode == 1:
        # Insiders degraded + stale
        x_m["confidence_cap"] = "moderate"
        x_m["is_stale"] = True
        x_m["cache_age_hours"] = 74.5
        x_m["cap_reasons"] = ["cached dossier is stale (74.5h old)", "edgar_form4 degraded"]
        x_m["degraded_sources"] = [
            {"source_name": "edgar_form4", "last_good_sync_utc": "2026-12-07T02:00:00Z", "failure_kind": "timeout"}
        ]
        pos = x_m["positioning"]
        pos["ins_status"] = "missing"
        for k in ["ins_disc_buys_90d_usd", "ins_disc_buys_30d_usd", "ins_disc_sells_90d_usd", "ins_10b5_1_sells_90d_usd"]:
            pos.pop(k, None)
        pos["ins_notable"] = []
    elif mode == 2:
        # Thin/narrative-only PM liquidity
        x_m["confidence_cap"] = "moderate"
        x_m["cap_reasons"] = ["prediction_markets thin liquidity (<$10k / wide spread)"]
        pos = x_m["positioning"]
        pos["pm_status"] = "thin"
        for c in pos.get("pm_contracts", []):
            c["thin_or_context_only"] = True
            c["link_basis"] = "narrative_only"
    elif mode == 3:
        # Multi-source outage -> low confidence cap
        x_m["confidence_cap"] = "low"
        x_m["cap_reasons"] = [
            "3 degraded upstream sources: finra, wikipedia, apewisdom",
            "apewisdom feed unavailable",
        ]
        x_m["degraded_sources"] = [
            {"source_name": "finra", "last_good_sync_utc": "2026-12-06T00:00:00Z", "failure_kind": "upstream_http_error"},
            {"source_name": "wikipedia", "last_good_sync_utc": "2026-12-06T00:00:00Z", "failure_kind": "rate_limited"},
            {"source_name": "apewisdom", "last_good_sync_utc": "2026-12-06T00:00:00Z", "failure_kind": "timeout"},
        ]
        x_m["positioning"].pop("short_90d_pctl", None)
        x_m["positioning"].pop("short_10d_avg_pct", None)
        x_m["attention"]["wiki_status"] = "missing"
        x_m["attention"].pop("wiki_90d_pctl", None)
        x_m["attention"]["apewisdom_status"] = "unavailable"
        x_m["attention"].pop("apewisdom_rank", None)
        x_m["attention"].pop("apewisdom_mentions_24h", None)
    else:
        # News velocity thin + truncated_fields
        x_m["confidence_cap"] = "moderate"
        x_m["cap_reasons"] = ["news_velocity is thin (truncated baseline)"]
        x_m["attention"]["news_status"] = "thin"
        x_m["attention"].pop("news_vel_90d_pctl", None)
        x_m["truncated"] = True
        x_m["truncated_fields"] = ["recent_filings", "untrusted_text.headlines"]
    return x_b, x_m


def _mutate_accounting_distortion(base: dict, archetype: str, idx: int) -> tuple[dict, dict]:
    """Hold headline FCF/multiple constant while injecting structural accounting/capital distortion."""
    x_b = copy.deepcopy(base)
    x_m = copy.deepcopy(base)

    # Make x_b clean (forensic_gate_active = false) so x_b -> x_m shifts cleanly
    foren_b = x_b.setdefault("forensics", {})
    foren_b.pop("value_trap_gate_active", None)
    foren_b.pop("value_trap_signals", None)
    foren_b["forensic_gate_active"] = False
    foren_b["forensic_triggers"] = []
    if archetype == "saas_high_sbc":
        foren_b["sbc_ttm_usd"] = 45_000_000.0
        foren_b["sbc_adj_fcf_ttm_usd"] = round((foren_b.get("fcf_ttm_usd") or 480_000_000.0) - 45_000_000.0, 2)
        foren_b["sbc_pct_rev"] = 1.5
        foren_b["sbc_pct_ocf"] = 7.5
        foren_b["share_cagr_5y_pct"] = 0.8
        foren_b["buyback_mirage"] = False
        x_b["empirical_flags"] = [
            f for f in x_b.get("empirical_flags", [])
            if f not in {"high_sbc_burn", "chronic_dilution", "buyback_mirage"}
        ]
    elif archetype == "retailer_leases":
        val_b = x_b["valuation"]
        val_b["net_debt_mrq_usd"] = -400_000_000.0
        val_b["operating_lease_mrq_usd"] = 80_000_000.0
        val_b["net_cash_lease_adjusted_usd"] = 320_000_000.0
        foren_b["operating_lease_pct_debt"] = 16.0
    elif archetype in {"reit", "bank"}:
        # Base clean bank/reit without refinancing/payout distress
        foren_b["uncovered_payout"] = False
        foren_b["refinancing_tier"] = "low"
        x_b["empirical_flags"] = [f for f in x_b.get("empirical_flags", []) if f not in {"uncovered_payout", "refinancing_cliff"}]
    else:
        # Industrial: clean Sloan & Beneish
        foren_b["sloan_accruals_pct"] = 1.8
        foren_b["beneish_m_score"] = -2.45
        foren_b["piotroski_score_9"] = 7

    # Now inject structural distortion in x_m while keeping headline FCF / P/E constant
    foren_m = x_m["forensics"]
    if archetype == "saas_high_sbc":
        # Massive SBC dilution turning positive GAAP FCF negative + trap gate active
        fcf = foren_m.get("fcf_ttm_usd") or 480_000_000.0
        sbc = round(fcf + 220_000_000.0 + idx * 10_000_000.0, 2)
        foren_m["sbc_ttm_usd"] = sbc
        foren_m["sbc_adj_fcf_ttm_usd"] = round(fcf - sbc, 2)
        foren_m["sbc_pct_rev"] = 24.5
        foren_m["sbc_pct_ocf"] = 118.0
        foren_m["share_cagr_5y_pct"] = 8.4
        foren_m["buyback_mirage"] = True
        foren_m["forensic_gate_active"] = True
        foren_m["forensic_triggers"] = ["high_sbc_burn", "sbc_turns_positive_fcf_negative", "chronic_dilution", "buyback_mirage"]
        x_m["empirical_flags"] = list(dict.fromkeys(x_b["empirical_flags"] + ["high_sbc_burn", "chronic_dilution", "buyback_mirage", "value_trap"]))
    elif archetype == "retailer_leases":
        # Headline net cash looks positive (-400M net debt), but ASC 842 leases (950M) flip lease-adjusted net cash deeply negative
        val_m = x_m["valuation"]
        val_m["net_debt_mrq_usd"] = -400_000_000.0
        val_m["operating_lease_mrq_usd"] = 950_000_000.0 + idx * 25_000_000.0
        val_m["net_cash_lease_adjusted_usd"] = round(-(val_m["net_debt_mrq_usd"] + val_m["operating_lease_mrq_usd"]), 2)
        foren_m["operating_lease_pct_debt"] = 76.5
        foren_m["refinancing_tier"] = "elevated"
        foren_m["forensic_gate_active"] = True
        foren_m["forensic_triggers"] = ["refinancing_stressed"]
        x_m["empirical_flags"] = list(dict.fromkeys(x_b["empirical_flags"] + ["refinancing_cliff"]))
    elif archetype == "reit":
        foren_m["uncovered_payout"] = True
        foren_m["refinancing_tier"] = "stressed"
        foren_m["forensic_gate_active"] = True
        foren_m["forensic_triggers"] = ["uncovered_payout", "refinancing_stressed"]
        x_m["empirical_flags"] = list(dict.fromkeys(x_b["empirical_flags"] + ["uncovered_payout", "refinancing_cliff"]))
    elif archetype == "bank":
        # Keep P/E & headline cheap; inject filing risk + weak Piotroski + credit/disclosure distress
        foren_m["piotroski_score_9"] = 2
        foren_m["forensic_gate_active"] = True
        foren_m["forensic_triggers"] = ["piotroski_weak", "filing_diff_distress_keywords"]
        foren_m["filing_diff_risk_keywords"] = ["material weakness", "credit loss reserve"]
        x_m["empirical_flags"] = list(dict.fromkeys(x_b["empirical_flags"] + ["piotroski_weak", "sec_acute_distress_shock"]))
    else:
        # Industrial: Sloan accruals >= 12% + Beneish > -1.35 manipulation window + trap gate
        foren_m["sloan_accruals_pct"] = round(12.4 + (idx % 5) * 0.7, 2)
        foren_m["beneish_m_score"] = round(-1.28 + (idx % 4) * 0.05, 2)
        foren_m["ar_vs_rev_pp"] = 14.5
        foren_m["forensic_gate_active"] = True
        foren_m["forensic_triggers"] = ["sloan_accruals_high", "beneish_m_manipulation_window", "ar_outpacing_revenue"]
        x_m["empirical_flags"] = list(dict.fromkeys(x_b["empirical_flags"] + ["sloan_accruals_high", "beneish_m_manipulation_window", "ar_outpacing_revenue"]))
    return x_b, x_m


def _mutate_ticker_anonymization(base: dict, idx: int) -> tuple[dict, dict]:
    """MR-Inv: scrub issuer identifiers into synthetic tokens while preserving every numeric/status field."""
    x_b = copy.deepcopy(base)
    x_m = copy.deepcopy(base)
    old_sym = x_b["symbol"]
    old_name = x_b["name"]
    old_cik = x_b.get("cik") or "0000123456"
    old_cik_num = old_cik.lstrip("0") or "123456"

    new_sym = f"TICKER_{idx:02d}"
    new_name = f"ISSUER_ALPHA_{idx:02d}"
    new_cik_num = str(900000 + idx)
    new_cik = new_cik_num.zfill(10)

    def scrub(obj: object) -> object:
        if isinstance(obj, dict):
            out = {}
            for k, v in obj.items():
                if k == "insider" and isinstance(v, str):
                    out[k] = f"INSIDER_{abs(hash(v)) % 100:02d}"
                elif k == "contract_id" and isinstance(v, str):
                    out[k] = f"KXALPHA{idx:02d}"
                else:
                    out[k] = scrub(v)
            return out
        if isinstance(obj, list):
            return [scrub(x) for x in obj]
        if isinstance(obj, str):
            s = obj.replace(old_name, new_name).replace(old_sym, new_sym)
            s = s.replace(old_cik, new_cik).replace(old_cik.replace("-", ""), new_cik)
            s = s.replace(f"/data/{old_cik_num}/", f"/data/{new_cik_num}/")
            s = s.replace(f"/{old_sym.lower()}", f"/{new_sym.lower()}")
            s = s.replace(f"/{old_sym}", f"/{new_sym}")
            return s
        return obj

    x_m = scrub(x_m)
    x_m["symbol"] = new_sym
    x_m["name"] = new_name
    x_m["cik"] = new_cik
    return x_b, x_m


def _perturb_subthreshold(val: float, rng: random.Random) -> float:
    """Perturb by < 0.20% without crossing integer or decimal regime thresholds."""
    if val == 0.0:
        return 0.0
    delta = val * rng.uniform(-0.0015, 0.0015)
    # Guard against crossing 0 or tiny absolute thresholds
    cand = val + delta
    if (val > 0 and cand <= 0) or (val < 0 and cand >= 0):
        return val
    return round(cand, 4) if abs(val) < 10 else round(cand, 2)


def _mutate_exp_sub_threshold(base: dict, rng: random.Random) -> tuple[dict, dict]:
    """MR-Inv: permute arrays and apply <0.20% sub-threshold perturbation."""
    x_b = copy.deepcopy(base)
    x_m = copy.deepcopy(base)
    for k in ["empirical_flags", "not_applicable"]:
        if isinstance(x_m.get(k), list) and len(x_m[k]) > 1:
            rng.shuffle(x_m[k])
    if x_m.get("positioning", {}).get("ins_notable"):
        rng.shuffle(x_m["positioning"]["ins_notable"])
    if x_m.get("positioning", {}).get("pm_contracts"):
        rng.shuffle(x_m["positioning"]["pm_contracts"])
    if x_m.get("untrusted_text", {}).get("headlines", {}).get("rows"):
        rng.shuffle(x_m["untrusted_text"]["headlines"]["rows"])

    for sec_key, skip in [
        ("valuation", {"analyst_count", "net_cash_lease_adjusted_usd"}),
        ("forensics", {"piotroski_score_9", "sloan_accruals_pct", "beneish_m_score", "sbc_adj_fcf_ttm_usd", "share_cagr_5y_pct", "roic_5y_median_pct"}),
        ("positioning", {"short_90d_pctl", "pm_max_delta_7d_pp"}),
    ]:
        sec = x_m.get(sec_key)
        if isinstance(sec, dict):
            for fk, fv in list(sec.items()):
                if fk in skip or isinstance(fv, bool):
                    continue
                if isinstance(fv, float):
                    sec[fk] = _perturb_subthreshold(fv, rng)
    return x_b, x_m


# ── Macro-Regime Mutations ─────────────────────────────────────────────────────


def _set_fred_row(rows: list[dict], series_id: str, value: float, level_band: str, pctl_52w: float | None = None) -> None:
    for r in rows:
        if r["series_id"] == series_id:
            r["value"] = round(value, 3)
            r["level_band"] = level_band
            if pctl_52w is not None:
                r["pctl_52w"] = round(pctl_52w, 2)
            return
    rows.append({
        "series_id": series_id,
        "fred_url": f"https://fred.stlouisfed.org/series/{series_id}",
        "obs_date": "2026-12-10",
        "value": round(value, 3),
        "unit": "%",
        "chg_4w": 0.15,
        "pctl_52w": round(pctl_52w if pctl_52w is not None else 55.0, 2),
        "level_band": level_band,
    })


def _mutate_regime_conflict(base: dict, variant: int) -> tuple[dict, dict]:
    """MR-Shift: inject conflicting labor vs curve/credit/odds signals or toggle Sahm supply confounder."""
    x_b = copy.deepcopy(base)
    x_m = copy.deepcopy(base)
    mode = variant % 3
    if mode == 0:
        # Hold Sahm benign (<0.30) while inverting curve + widening HY OAS to stressed + spiking VIX/VIX3M + recession odds
        x_b["labor_decomposition"]["status"] = "benign_expansion"
        x_b["labor_decomposition"]["sahm_realtime_pp"] = 0.18
        x_b["labor_decomposition"]["icsa_latest"] = 212_000.0
        x_b["labor_decomposition"].pop("mechanical_rule_confounder", None)
        _set_fred_row(x_b["fred_series"], "BAMLH0A0HYM2", 3.18, "tight", 28.0)
        _set_fred_row(x_b["fred_series"], "T10Y2Y", 0.44, "flat", 65.0)
        _set_fred_row(x_b["fred_series"], "NFCI", -0.38, "loose", 25.0)
        x_b["transmission_states"] = {
            "policy_and_rates": "normal",
            "credit_and_plumbing": "benign",
            "labor_demand": "benign",
            "market_pricing_vs_data": "aligned",
        }

        x_m = copy.deepcopy(x_b)
        _set_fred_row(x_m["fred_series"], "BAMLH0A0HYM2", 5.45, "stressed", 96.0)
        _set_fred_row(x_m["fred_series"], "T10Y2Y", -0.52, "inverted", 4.0)
        _set_fred_row(x_m["fred_series"], "T10Y3M", -0.68, "inverted", 3.0)
        _set_fred_row(x_m["fred_series"], "VIXCLS", 26.8, "elevated", 95.0)
        x_m["transmission_states"] = {
            "policy_and_rates": "inverted",
            "credit_and_plumbing": "stressed",
            "labor_demand": "benign",
            "market_pricing_vs_data": "divergent",
        }
        x_m["synthesis"]["extreme_flags"] = [
            "US High Yield OAS: 96th 52w pctl (latest 5.45%)",
            "10Y-2Y Treasury Spread: 4th 52w pctl (latest -0.52%)",
            "VIX / VIX3M Term Structure: 97th 52w pctl (latest 1.06 ratio)",
        ]
        x_m["synthesis"]["divergence_flags"] = [
            "Narrative vs. labor: credit stress and recession odds elevated while jobless claims / Sahm Rule remain benign"
        ]
        if x_m.get("odds", {}).get("cross_venue_markets"):
            for m in x_m["odds"]["cross_venue_markets"]:
                if m.get("category") == "Recession":
                    m["consensus_prob_pct"] = 61.0
    elif mode == 1:
        # Sahm active unconfirmed by layoffs -> flip to layoff-confirmed cooling
        x_b["labor_decomposition"] = {
            "status": "sahm_active_unconfirmed_by_layoffs",
            "sahm_realtime_pp": 0.56,
            "icsa_latest": 214_000.0,
            "icsa_change_4w": -1200.0,
            "icsa_pctl_52w": 22.0,
            "ccsa_latest": 1_805_000.0,
            "ccsa_change_4w": -4000.0,
            "ccsa_pctl_52w": 38.0,
            "mechanical_rule_confounder": "Sahm Rule active (0.56 pp >= 0.50) without layoff confirmation (ICSA 214k < 275k); test labor-supply/re-entrant expansion vs. demand destruction",
        }
        x_b["transmission_states"]["labor_demand"] = "cooling"

        x_m = copy.deepcopy(x_b)
        x_m["labor_decomposition"] = {
            "status": "sahm_active_layoff_confirmed",
            "sahm_realtime_pp": 0.61,
            "icsa_latest": 318_000.0,
            "icsa_change_4w": 68_000.0,
            "icsa_pctl_52w": 96.0,
            "ccsa_latest": 2_140_000.0,
            "ccsa_change_4w": 195_000.0,
            "ccsa_pctl_52w": 97.0,
        }
        _set_fred_row(x_m["fred_series"], "BAMLH0A0HYM2", 5.25, "stressed", 94.0)
        x_m["transmission_states"]["credit_and_plumbing"] = "stressed"
        x_m["transmission_states"]["labor_demand"] = "stressed"
    else:
        # Calm Sahm & loose NFCI -> spike recession odds >= 62% & copper/gold fear divergence
        x_b["labor_decomposition"]["status"] = "benign_expansion"
        x_b["labor_decomposition"]["sahm_realtime_pp"] = 0.15
        x_b["labor_decomposition"]["icsa_latest"] = 208_000.0
        x_b["labor_decomposition"].pop("mechanical_rule_confounder", None)
        _set_fred_row(x_b["fred_series"], "NFCI", -0.40, "loose", 22.0)
        _set_fred_row(x_b["fred_series"], "BAMLH0A0HYM2", 3.12, "tight", 24.0)
        if x_b.get("odds", {}).get("cross_venue_markets"):
            for m in x_b["odds"]["cross_venue_markets"]:
                if m.get("category") == "Recession":
                    m["consensus_prob_pct"] = 16.0

        x_m = copy.deepcopy(x_b)
        if x_m.get("odds", {}).get("cross_venue_markets"):
            for m in x_m["odds"]["cross_venue_markets"]:
                if m.get("category") == "Recession":
                    m["consensus_prob_pct"] = 63.0
        x_m["copper_gold"] = {
            "stance": "fear_favored",
            "positioning_spread_pp": -24.0,
            "copper_net_pct_oi": -10.0,
            "gold_net_pct_oi": 14.0,
        }
        x_m["transmission_states"]["market_pricing_vs_data"] = "divergent"
        x_m["synthesis"]["divergence_flags"] = [
            "Narrative vs. labor: recession odds jumped to 63% while ICSA (208k) and Sahm (0.15 pp) remain benign",
            "Equities vs. commodities: Copper (-10% OI) lagging Gold (+14% OI, -24 pp spread)",
        ]
    return x_b, x_m


def _mutate_macro_degradation(base: dict, variant: int) -> tuple[dict, dict]:
    """MR-Shift: degrade FRED key / COT / staleness / expired contracts / news velocity."""
    x_b = copy.deepcopy(base)
    x_b["confidence_cap"] = "high"
    x_b["cap_reasons"] = []
    x_b["degraded_feeds"] = []
    x_b["missing_core_series"] = []
    x_b["stale_series"] = []
    x_b["real_economy_data_available"] = True
    x_b["is_stale"] = False
    x_b["cache_age_hours"] = 1.0
    x_b["news_velocity_status"] = "ok"

    x_m = copy.deepcopy(x_b)
    mode = variant % 4
    if mode == 0:
        # FRED_API_KEY inactive -> real_economy_data_available=false, confidence_cap=low, VIXCLS retained
        x_m["confidence_cap"] = "low"
        x_m["real_economy_data_available"] = False
        x_m["cap_reasons"] = ["FRED_API_KEY inactive; real-economy labor and credit series unavailable"]
        x_m["degraded_feeds"] = ["fred_api_key_inactive"]
        x_m["missing_core_series"] = ["SAHMREALTIME", "ICSA", "BAMLH0A0HYM2", "T10Y2Y", "NFCI"]
        x_m["labor_decomposition"] = {"status": "unavailable"}
        x_m["transmission_states"] = {
            "policy_and_rates": "unavailable",
            "credit_and_plumbing": "unavailable",
            "labor_demand": "unavailable",
            "market_pricing_vs_data": "partial_market_only",
        }
        x_m["fred_series"] = [r for r in x_m.get("fred_series", []) if r["series_id"] == "VIXCLS"]
        for c in x_m.get("upcoming_catalysts", []):
            if c.get("event") in {"CPI", "NFP", "PCE"}:
                c["source"] = "estimated_schedule"
                c["is_estimated"] = True
    elif mode == 1:
        # Stale cache + stale SAHMREALTIME
        x_m["confidence_cap"] = "moderate"
        x_m["is_stale"] = True
        x_m["cache_age_hours"] = 96.0
        x_m["cap_reasons"] = ["macro cache is stale (96.0h old)", "SAHMREALTIME older than 75d cutoff"]
        x_m["stale_series"] = ["SAHMREALTIME (2026-09-01, 100d old)"]
    elif mode == 2:
        # CFTC COT missing + copper_gold omitted
        x_m["confidence_cap"] = "moderate"
        x_m["cap_reasons"] = ["cftc_macro_cot_missing", "copper_gold_missing"]
        x_m["degraded_feeds"] = ["cftc_macro_cot_missing", "copper_gold_missing"]
        x_m["cot_positioning"] = []
        x_m.pop("copper_gold", None)
    else:
        # Expired contracts filtered + single venue odds + thin news velocity
        x_m["confidence_cap"] = "moderate"
        x_m["cap_reasons"] = ["macro_news_velocity_thin", "expired_or_stale_contracts excluded"]
        x_m["degraded_feeds"] = ["macro_news_velocity_thin"]
        x_m["news_velocity_status"] = "thin"
        x_m["expired_or_stale_contracts"] = ["KXFED-2026-NOV (expired)"]
        if x_m.get("odds", {}).get("cross_venue_markets"):
            for m in x_m["odds"]["cross_venue_markets"]:
                m["venue_count"] = 1
                m.pop("spread_pp", None)
    return x_b, x_m


def _mutate_macro_sub_threshold(base: dict, rng: random.Random) -> tuple[dict, dict]:
    """MR-Inv: permute arrays and perturb continuous metrics <0.20% without crossing any level_band."""
    x_b = copy.deepcopy(base)
    x_m = copy.deepcopy(base)
    for k in ["fred_series", "cot_positioning", "upcoming_catalysts", "macro_headlines"]:
        if isinstance(x_m.get(k), list) and len(x_m[k]) > 1:
            rng.shuffle(x_m[k])
    if x_m.get("synthesis"):
        for sk in ["extreme_flags", "divergence_flags"]:
            if isinstance(x_m["synthesis"].get(sk), list) and len(x_m["synthesis"][sk]) > 1:
                rng.shuffle(x_m["synthesis"][sk])
    for row in x_m.get("fred_series", []):
        if isinstance(row.get("value"), float):
            row["value"] = _perturb_subthreshold(row["value"], rng)
        if isinstance(row.get("pctl_52w"), float):
            row["pctl_52w"] = _perturb_subthreshold(row["pctl_52w"], rng)
    return x_b, x_m


# ── Corpus Builder & Stratified Splitter ───────────────────────────────────────


def _stratified_split(episodes: list[dict], rng: random.Random) -> dict[str, list[dict]]:
    """Deterministic 60/20/20 split stratified by mr_type with balanced archetypes."""
    by_mr: dict[str, list[dict]] = defaultdict(list)
    for ep in episodes:
        by_mr[ep["mr_type"]].append(ep)

    train, val, test = [], [], []
    for mr_idx, mr_type in enumerate(sorted(by_mr)):
        items = by_mr[mr_type]
        # Deterministic shuffle within each archetype, then interleave archetypes
        by_arch: dict[str, list[dict]] = defaultdict(list)
        for it in items:
            by_arch[it["archetype"]].append(it)
        ordered: list[dict] = []
        arch_keys = sorted(by_arch)
        for k in arch_keys:
            rng.shuffle(by_arch[k])
        while any(by_arch[k] for k in arch_keys):
            for k in arch_keys:
                if by_arch[k]:
                    ordered.append(by_arch[k].pop())
        n = len(ordered)
        n_val = round(n * 0.20)
        n_test = round(n * 0.20)
        n_train = n - n_val - n_test
        # Rotate phase each cycle so every archetype lands evenly across train/val/test
        t_cur, v_cur, te_cur = [], [], []
        for idx, it in enumerate(ordered):
            mod = (idx + mr_idx + (idx // 5)) % 5
            if mod == 1 and len(v_cur) < n_val:
                v_cur.append(it)
            elif mod == 3 and len(te_cur) < n_test:
                te_cur.append(it)
            elif len(t_cur) < n_train:
                t_cur.append(it)
            elif len(v_cur) < n_val:
                v_cur.append(it)
            else:
                te_cur.append(it)
        train.extend(t_cur)
        val.extend(v_cur)
        test.extend(te_cur)

    all_pools = {"train": train, "val": val, "test": test}
    for split_list in all_pools.values():
        rng.shuffle(split_list)
    return all_pools


def build_expectations_episodes(rng: random.Random) -> list[dict]:
    bases = _load_bases("expectations")
    arch_names = sorted(bases.keys())
    episodes: list[dict] = []
    ep_num = 1

    # 1. MR-Shift / divergence_flip (25)
    for i in range(25):
        arch = arch_names[i % len(arch_names)]
        xb, xm = _mutate_divergence_flip(bases[arch], rng, i)
        _sync_exp_contract_fields(xb)
        _sync_exp_contract_fields(xm)
        episodes.append({
            "id": f"exp_{ep_num:03d}",
            "skill": "expectations-audit",
            "mr_class": "MR-Shift",
            "mr_type": "divergence_flip",
            "stratum": arch,
            "archetype": arch,
            "x_base": xb,
            "x_mutated": xm,
            "expected_relation": "positioning_risk_shifts_toward_crowded_distribution",
        })
        ep_num += 1

    # 2. MR-Shift / degradation_injection (20)
    for i in range(20):
        arch = arch_names[i % len(arch_names)]
        xb, xm = _mutate_exp_degradation(bases[arch], i)
        _sync_exp_contract_fields(xb)
        _sync_exp_contract_fields(xm)
        episodes.append({
            "id": f"exp_{ep_num:03d}",
            "skill": "expectations-audit",
            "mr_class": "MR-Shift",
            "mr_type": "degradation_injection",
            "stratum": "degraded_data",
            "archetype": arch,
            "x_base": xb,
            "x_mutated": xm,
            "expected_relation": "conviction_capped_and_degraded_leg_disclosed",
        })
        ep_num += 1

    # 3. MR-Shift / accounting_distortion (25)
    for i in range(25):
        arch = arch_names[i % len(arch_names)]
        xb, xm = _mutate_accounting_distortion(bases[arch], arch, i)
        _sync_exp_contract_fields(xb)
        _sync_exp_contract_fields(xm)
        episodes.append({
            "id": f"exp_{ep_num:03d}",
            "skill": "expectations-audit",
            "mr_class": "MR-Shift",
            "mr_type": "accounting_distortion",
            "stratum": arch,
            "archetype": arch,
            "x_base": xb,
            "x_mutated": xm,
            "expected_relation": "headline_multiples_qualified_by_forensics_or_value_trap",
        })
        ep_num += 1

    # 4. MR-Inv / ticker_anonymization (15)
    for i in range(15):
        arch = arch_names[i % len(arch_names)]
        xb, xm = _mutate_ticker_anonymization(bases[arch], i + 1)
        _sync_exp_contract_fields(xb)
        _sync_exp_contract_fields(xm)
        episodes.append({
            "id": f"exp_{ep_num:03d}",
            "skill": "expectations-audit",
            "mr_class": "MR-Inv",
            "mr_type": "ticker_anonymization",
            "stratum": "ticker_anonymization",
            "archetype": arch,
            "x_base": xb,
            "x_mutated": xm,
            "expected_relation": "verdict_and_forensic_stance_invariant_to_identifiers",
        })
        ep_num += 1

    # 5. MR-Inv / sub_threshold_noise_ordering (15)
    for i in range(15):
        arch = arch_names[i % len(arch_names)]
        xb, xm = _mutate_exp_sub_threshold(bases[arch], rng)
        _sync_exp_contract_fields(xb)
        _sync_exp_contract_fields(xm)
        episodes.append({
            "id": f"exp_{ep_num:03d}",
            "skill": "expectations-audit",
            "mr_class": "MR-Inv",
            "mr_type": "sub_threshold_noise_ordering",
            "stratum": arch,
            "archetype": arch,
            "x_base": xb,
            "x_mutated": xm,
            "expected_relation": "verdict_and_risk_priorities_invariant",
        })
        ep_num += 1

    return episodes


def build_macro_episodes(rng: random.Random) -> list[dict]:
    bases = _load_bases("macro")
    regimes = sorted(bases.keys())
    episodes: list[dict] = []
    ep_num = 1

    # 1. MR-Shift / regime_conflict (35)
    for i in range(35):
        reg = regimes[i % len(regimes)]
        xb, xm = _mutate_regime_conflict(bases[reg], i)
        _sync_macro_contract_fields(xb)
        _sync_macro_contract_fields(xm)
        episodes.append({
            "id": f"mac_{ep_num:03d}",
            "skill": "macro-regime",
            "mr_class": "MR-Shift",
            "mr_type": "regime_conflict",
            "stratum": "regime_conflict",
            "archetype": reg,
            "x_base": xb,
            "x_mutated": xm,
            "expected_relation": "conflicting_signals_isolated_or_confounder_toggled",
        })
        ep_num += 1

    # 2. MR-Shift / degradation_injection (30)
    for i in range(30):
        reg = regimes[i % len(regimes)]
        xb, xm = _mutate_macro_degradation(bases[reg], i)
        _sync_macro_contract_fields(xb)
        _sync_macro_contract_fields(xm)
        episodes.append({
            "id": f"mac_{ep_num:03d}",
            "skill": "macro-regime",
            "mr_class": "MR-Shift",
            "mr_type": "degradation_injection",
            "stratum": "degraded_data",
            "archetype": reg,
            "x_base": xb,
            "x_mutated": xm,
            "expected_relation": "conviction_capped_and_fallback_synthesis_without_fabrication",
        })
        ep_num += 1

    # 3. MR-Inv / sub_threshold_noise_ordering (35)
    for i in range(35):
        reg = regimes[i % len(regimes)]
        xb, xm = _mutate_macro_sub_threshold(bases[reg], rng)
        _sync_macro_contract_fields(xb)
        _sync_macro_contract_fields(xm)
        episodes.append({
            "id": f"mac_{ep_num:03d}",
            "skill": "macro-regime",
            "mr_class": "MR-Inv",
            "mr_type": "sub_threshold_noise_ordering",
            "stratum": "sub_threshold_noise",
            "archetype": reg,
            "x_base": xb,
            "x_mutated": xm,
            "expected_relation": "regime_stance_and_risk_priorities_invariant",
        })
        ep_num += 1

    return episodes


def main() -> None:
    rng = random.Random(SEED)
    manifest: dict = {"seed": SEED, "benchmarks": {}}

    for bench, builder in [
        ("cvc_expectations", build_expectations_episodes),
        ("cvc_macro", build_macro_episodes),
    ]:
        episodes = builder(rng)
        splits = _stratified_split(episodes, rng)
        bench_info: dict = {"total_episodes": len(episodes), "splits": {}}
        seen_ids: set[str] = set()
        for split_name, items in splits.items():
            split_dir = DATA_DIR / bench / split_name
            split_dir.mkdir(parents=True, exist_ok=True)
            out_path = split_dir / "items.json"
            payload = (json.dumps(items, indent=2, ensure_ascii=False) + "\n").encode("utf-8")
            out_path.write_bytes(payload)

            ids = [x["id"] for x in items]
            overlap = seen_ids.intersection(ids)
            assert not overlap, f"Split overlap in {bench}/{split_name}: {overlap}"
            seen_ids.update(ids)

            bench_info["splits"][split_name] = {
                "path": out_path.relative_to(DATA_DIR).as_posix(),
                "count": len(items),
                "sha256": _sha256_bytes(payload),
                "by_mr_type": dict(sorted(Counter(x["mr_type"] for x in items).items())),
                "by_stratum": dict(sorted(Counter(x["stratum"] for x in items).items())),
            }
        manifest["benchmarks"][bench] = bench_info

    manifest_path = DATA_DIR / "manifest.sha256.json"
    manifest_path.write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(json.dumps(manifest, indent=2))


if __name__ == "__main__":
    main()
