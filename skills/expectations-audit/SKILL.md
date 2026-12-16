---
name: expectations-audit
description: Run a Marks second-level expectations audit on a US stock, filing diff, or watchlist via `cvc`, writing a memo to `~/cvc/YYYY-MM-DD/<report-slug>.md`.
---

# Expectations Audit (`crowd-vs-cash`)

Save memo to `~/cvc/YYYY-MM-DD/<report-slug>.md` before replying; follow `AGENTS.md`.

## 1. Local-First Isolation, Recovery & Units

* **Local-First Isolation:** Query `get_dossier`, `get_filing_diff`, `scan_watchlist`, `get_macro_regime` (macro -> `macro-regime`) before web search. `sync_ticker` is the sole network tool (cache-only; `watch=true` enrolls `tracked_tickers`).
* **Recovery:** Recover `truncated_fields` via `get_dossier(ticker, section="all")` or `section` (`valuation`, `forensics`, `positioning`, `attention`, `diff`) + `since` (`last`, `7d`, `30d`). Call `get_filing_diff(ticker)` for `modal_hardening_count`, `thesis_drift_excerpt`, `prev_accession` when `filing_diff_risk_keywords`, `filing_diffs_preview`, or `acute_events_90d` is set. On `scan_watchlist`, verify `action_review_required` via `get_dossier` (else cap `Moderate` + `watchlist_scan_forensics_unverified`).
* **Tags & Units:** `[CONFIRMED: <accession_no | H# | contract_id | FINRA | XBRL>]` (`accession_no` in tags, EDGAR URLs in `Caveats & Citations`), `[ESTIMATED: <formula>]`, `[INFERRED: <reasoning>]`. Units: `pp` (`expectations_gap_pp`, `delta_7d_pp`), `%` (`ar_stretch_pct`, `inv_stretch_pct`), `days` (`delta_dso_days`, `delta_dio_days`), `bps` (`hy_oas_bps`). Horizons: `TTM`, `MRQ`, `5y`, `90d`, `30d`, `10d`, `7d`, `3d`, `24h`. Use `"analyst buy rating"`, `"FINRA daily short volume (not short interest)"`.

## 2. Verdict Selection & Qualitative Gate

Rust emits `allowed_verdicts`, `quant_prior_verdict`, `downgrade_triggers`, `confidence_cap`. Copy `Classification` verbatim from `allowed_verdicts`; enforce `Conviction <= confidence_cap`. Adopt single-entry `allowed_verdicts` directly.

* **Qualitative Gate:** Never short-circuit `quant_prior_verdict` when `downgrade_triggers` is non-empty:
  - `filing_diff_adverse_redline` -> call `get_filing_diff`; check `modal_hardening_count`, `thesis_drift_excerpt`, `risk_keywords`.
  - `acute_sec_event_review` -> check `acute_events_90d`; separate uncured `is_distress_shock`/`delinquent_active`/`material_sec_debt_shock` from `cured_timely`/`cured_late` `nt_filing_state`.
  - `attention_spike_negative_catalyst` -> audit `untrusted_text` (`H#`) for adverse catalysts vs. sarcasm without echoing digits.
  Downgrade to a stricter `allowed_verdicts` option if disconfirmed; else adopt `quant_prior_verdict`.
* **Marks `Regime`:** `Contrarian Undervalued Divergence` -> `"Uninvestable" Discomfort`; `Crowded Popularity Risk` -> `Pedestal of Popularity`; `Value Trap` -> `Pedestal of Popularity` if `crowd_state == elevated`, else `Mid-Range Consensus`; others -> `Mid-Range Consensus`.

## 3. Second-Level Analytical Interpretation

* **SBC & Reverse-DCF:** Reconcile pre-SBC `fcf_yield_ttm_pct` (`fcf_yield_basis`, `fcf_ttm_usd`) vs. post-SBC `sbc_adj_fcf_ttm_usd`, `sbc_pct_fcf`, `sbc_pct_ocf`, `net_shareholder_yield_ttm_pct`, `share_cagr_pct`, `share_cagr_horizon_yrs`, `buyback_mirage`. `implied_fcf_cagr_pct` and `expectations_gap_pp` are Reverse-DCF outputs on post-SBC FCF vs. `realized_fcf_cagr_5y_pct` (no WACC). If `sbc_adj_fcf_ttm_usd <= 0` (`sbc_turns_positive_fcf_negative`/`saas_high_sbc`), Reverse-DCF is omitted.
* **EV, Leases & Refi:** If `operating_lease_mrq_usd` or `retailer_leases` (`archetype_tags`) appears, note `enterprise_value_usd` and `roic_5y_median_pct` exclude ASC 842 leases; reconcile `operating_lease_mrq_usd` (`operating_lease_pct_debt`) and `net_debt_lease_adjusted_usd`. Check `refinancing_tier`, `refi_cliff_active`, `st_debt_pct_total_debt`, `interest_cov_ttm_x`, `hy_oas_bps`.
* **Accruals & Sectors:** `sloan_accruals_pct < 0` is healthy cash backing. Contrast `beneish_m_score` vs. `m_score_ex_hypergrowth`. `pe_suppression_reason == outlier_gt200` means `>200x` (`pe_ttm_display`, `earnings_yield_ttm_pct`). Honor `not_applicable`: `bank_or_insurer` -> `pb_mrq_x`, `pb_5y_pctl`, `pb_discount_to_book_pct`, insiders, EPS revisions, filings; `reit` -> `reit_ffo_proxy_usd`, `uncovered_payout`, `refi_pro_forma_cov_x`, `st_debt_pct_total_debt`, `share_cagr_pct`, `pb_mrq_x`.
* **Insiders & Crowd:** Separate discretionary Form 4 (`ins_regime`, `ins_net_90d_usd`, `ins_disc_buys_30d_usd`, `ins_disc_sells_90d_usd`) from `10b5-1` (`ins_10b5_1_sells_90d_usd`) and exercise-financed (`ins_ex_fin_sells_90d_usd`). Weight `link_basis == direct_settlement` `pm_contracts`; discount `narrative_only`, `macro_proxy`, `thin_or_context_only == true`. No hype/neglect claims if `crowd_state == unconfirmed` or `retail_chatter_status == thin`.

## 4. Memo Structure

1. `### Verdict & Conviction` — `**Classification:** <allowed_verdicts>` | `**Conviction:** <level>` | `**Regime:** <regime>` + `**Core Thesis:**` (1–2 sentences).
2. `### Evidence Snapshot` — 3-row table (`**Valuation & Growth**`, `**Forensics & Filings**`, `**Positioning & Crowd**`; cols: `Priced-In / Crowd`, `Cash Reality`, `Guard / Source`), 3–4 metrics/cell (`$B`/`$M`/`$k`, horizons, IDs).
3. `### Second-Level Synthesis` — 3 bullets (`* **Consensus Error / Alignment:**`, `* **Forensic Gate & Archetype Test:**`, `* **Pendulum & Asymmetry:**` + `changes_since_last_scan`), 1–3 causal sentences each.
4. `### Falsification & Caveats` — `* **Kill Criteria:**` (`falsification_anchors`), `* **Why the Crowd Could Be Right:**` (1–3 sentences), `* **Caveats & Citations:**` (echo `active_warnings` verbatim, IDs/URLs/`H#`, disclaimer), footer `Primary_Falsifier:` / `Degraded_Legs:`.
