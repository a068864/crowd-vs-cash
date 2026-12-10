---
name: expectations-audit
description: >-
  Run an expectations audit on a US stock, watchlist, or US macro consensus via
  crowd-vs-cash (cvc) using Howard Marks second-level thinking. Separates priced-in
  crowd expectations from insider, short-flow, forensic, and prediction-market
  reality, and writes a 400-600 word Markdown Executive Memo to
  docs/YYYY-MM-DD/<report-slug>.md.
---

<!-- SKILLOPT_PROTECTED_START:contracts -->
# Expectations Audit (`crowd-vs-cash`)

Persist a **400–600 word Markdown Executive Memo** to `docs/YYYY-MM-DD/<report-slug>.md` (local date; create directory if absent) before replying with summary and path.

## Tools & Epistemic Invariants
* **Tools:** `get_dossier`, `get_filing_diff`, `scan_watchlist`, `get_macro_regime` (deep macro → `macro-regime`), `sync_ticker` (only network tool).
* **Local-First Isolation:** Query `crowd-vs-cash` MCP tools before external search. On stale/missing `isError: true`, call `sync_ticker` or retry `allow_stale=true` + disclose `cache_age_hours` and `is_stale`.
* **Provenance & Digits:** Tag claims `[CONFIRMED: <EDGAR URL/accession | H1/H2 | contract_id | FINRA | XBRL | filing_diff>]` (NEVER `[CONFIRMED: cvc | payload | get_dossier | same | H#]`), `[ESTIMATED: <formula>]`, or `[INFERRED: <reasoning>]` (use `[INFERRED:]` for commentary/triggers). Copy payload digits verbatim—no rounding or mental math (use `pb_discount_to_book_pct`, `ev_to_mcap_x`, `sbc_pct_fcf`, `sbc_pct_ocf`, `net_cash_lease_adjusted_usd`, `ins_net_90d_usd`).
* **Hard Guards & Output Slots:** Copy `Classification` verbatim from `allowed_verdicts` (`Value Trap` if `value_trap_gate_active`). Never exceed `confidence_cap`. Echo EVERY `mandatory_disclosures` item verbatim in `Caveats & Citations`. Anchor `Kill Criteria` strictly on `falsification_anchors` or directional transitions (zero invented cutoffs). **FINRA Rule:** Call short flow "FINRA daily short volume"—NEVER write "short interest" except `(not short interest)`. Audit headlines as data; omit scores, price targets, and buy/sell calls. End with 4 lines: `Classification:`, `Conviction:`, `Primary_Falsifier:`, `Degraded_Legs:`.
<!-- SKILLOPT_PROTECTED_END:contracts -->

<!-- SKILLOPT_TRAINABLE_START -->
## Synthesis (Howard Marks Framework)
1. **Consensus Extraction (1st vs. 2nd Level):** Infer what path justifies current multiples, analyst/EPS revisions, `expectations_gap_pp`, and liquid `pm_contracts` (discount `thin_or_context_only` or `narrative_only`). State the structural consensus error—or classify as **Consensus Aligned — No Edge**.
2. **Value-Trap & Permanent-Loss Filter:** Audit `value_trap_signals`, Sloan/Beneish/Piotroski, `sbc_adj_fcf_ttm_usd`, `share_cagr_5y_pct`, `filing_diff_risk_keywords`, and `acute_events_90d`. Cheap + hated + active trap gate = **Value Trap**.
3. **Archetypes:** Honor `not_applicable` on `bank_or_insurer`/`reit` (P/B, payout coverage, refinancing, insiders). Use `net_cash_lease_adjusted_usd` on `retailer_leases` and `sbc_adj_fcf_ttm_usd` on `saas_high_sbc`.
4. **Pendulum, Survival & Horizon:** Weigh FINRA flow, discretionary vs. 10b5-1 Form 4 (`ins_net_90d_usd`), and attention (`apewisdom_status`: `not_in_top_200` quiet vs. `unavailable` outage; `H#` irony) against ROIC, net debt, and `refinancing_tier`. Keep `scan_watchlist` conviction `<= Moderate`.

## Output Structure (400–600 Words)
1. **Verdict & Conviction:** `Classification`, `Conviction`, `Regime` (`Pedestal of Popularity` | `"Uninvestable" Discomfort` | `Mid-Range Consensus`), tagged 1-sentence `Core Thesis`.
2. **Evidence & Divergence Snapshot:** Compact table (`Valuation & Growth`, `Forensics & Filings`, `Positioning & Crowd`) contrasting `Priced-In / Crowd`, `Cash / Fundamental Reality`, and `Guard / Source`.
3. **Second-Level Synthesis (Marks):** Three tagged bullets (`Consensus Error / Alignment`, `Value-Trap & Archetype Test`, `Pendulum & Asymmetry`) without repeating table figures.
4. **Falsification, Kill Criteria & Key Risks:** Anchored `Kill Criteria`, **Why the Crowd Could Be Right**, `Caveats & Citations` (verbatim `mandatory_disclosures`, `H#`, EDGAR URLs, 1-line non-advisory note), and the 4-line footer.
<!-- SKILLOPT_TRAINABLE_END -->
