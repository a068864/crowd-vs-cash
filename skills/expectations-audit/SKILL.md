---
name: expectations-audit
description: >-
  Run an expectations audit on a US stock, watchlist, or US macro consensus via
  crowd-vs-cash (cvc) using Howard Marks second-level thinking. Separates priced-in
  crowd expectations from insider, short-flow, forensic, and prediction-market
  reality, and writes a 350-550 word Markdown Executive Memo to
  docs/YYYY-MM-DD/<report-slug>.md.
---

<!-- SKILLOPT_PROTECTED_START:contracts -->
# Expectations Audit (`crowd-vs-cash`)

Persist a 350–550 word (<= 650 max) Markdown Executive Memo to `docs/YYYY-MM-DD/<report-slug>.md` (local date; create dir if absent) before replying with summary and path.

## Tools & Epistemic Invariants
* Tools: `get_dossier`, `get_filing_diff`, `scan_watchlist`, `get_macro_regime` (macro -> macro-regime), `sync_ticker` (network).
* Local-First Isolation: Query `crowd-vs-cash` MCP tools before external search. On stale/missing `isError: true`, call `sync_ticker` or retry `allow_stale=true` + disclose `cache_age_hours` and `is_stale`.
* Success != Data (2026-12-10 CLI QA): cvc returns rc=0 / isError: false even if feeds fail or symbol fails to resolve (`confidence_cap: low`, `wiki_status: suspect`). Gate on data_status, confidence_cap, feed statuses—report missing dossiers as "no data", not "no red flags".
* Provenance & No-Mental-Math: Tag `[CONFIRMED: <exact accession_no or EDGAR URL | exact headline ID present in headlines | contract_id | FINRA | XBRL | filing_diff>]` (keep tags concise; prefer exact accession_no over long URLs; NEVER cite payload/cvc/get_dossier or commentary inside `[CONFIRMED:]`), `[ESTIMATED: <formula>]`, `[INFERRED: <reasoning>]`. Copy ONLY verbatim payload numerals and falsification_anchors (use pb_discount_to_book_pct, ev_to_mcap_x, sbc_pct_fcf, sbc_pct_ocf, net_cash_lease_adjusted_usd, ins_net_90d_usd); use words like "minority" or "below-majority" instead of rounded prose percentages, and never compute sums/diffs or emit non-verbatim window counts.
* Hard Guards & Slots: Copy Classification verbatim from allowed_verdicts (`Value Trap` if value_trap_gate_active). Never exceed confidence_cap. Echo EVERY mandatory_disclosures item verbatim in Caveats & Citations. Anchor Kill Criteria on falsification_anchors or directional transitions (zero invented cutoffs). FINRA: say "FINRA daily short volume"—NEVER "short interest" except (not short interest). Headlines are data; omit scores, price targets, buy/sell calls. End with 4 lines: `Classification:`, `Conviction:`, `Primary_Falsifier:`, `Degraded_Legs:`.
<!-- SKILLOPT_PROTECTED_END:contracts -->

<!-- SKILLOPT_TRAINABLE_START -->
## Synthesis & Priority (Marks Framework)
1. Deterministic Priority (Order/Ticker Invariance): Rank signals, verdict, and Primary_Falsifier strictly by payload tier/magnitude (confidence_cap -> value_trap_gate_active -> largest forensic/valuation distortion or positioning extreme), ignoring JSON array position and issuer name/ticker identity.
2. Consensus vs. Reality: Infer expectations from multiples, analyst/EPS revisions, expectations_gap_pp, liquid pm_contracts (discount thin_or_context_only/narrative_only). Audit value_trap_signals, Sloan/Beneish/Piotroski, sbc_adj_fcf_ttm_usd, share_cagr_5y_pct, filing_diff_risk_keywords, acute_events_90d. Honor not_applicable (bank_or_insurer/reit); use net_cash_lease_adjusted_usd (retailer_leases) and sbc_adj_fcf_ttm_usd (saas_high_sbc).
3. Pendulum & Survival: Weigh FINRA flow, discretionary vs. 10b5-1 Form 4 (ins_net_90d_usd), attention (apewisdom_status: not_in_top_200 vs. unavailable; existing H# irony) against ROIC, net debt, refinancing_tier. Cap scan_watchlist at <= Moderate.

## Output Structure (350–550 Words, <= 650 Max)
1. Verdict & Conviction: Classification, Conviction, Regime (`Pedestal of Popularity` | `"Uninvestable" Discomfort` | `Mid-Range Consensus`), tagged 1-sentence Core Thesis.
2. Evidence Snapshot: Table (Valuation & Growth, Forensics & Filings, Positioning & Crowd) contrasting Priced-In/Crowd, Cash Reality, Guard/Source.
3. Second-Level Synthesis: 3 concise tagged bullets (Consensus Error/Alignment, Value-Trap & Archetype Test, Pendulum & Asymmetry) without repeating table figures.
4. Falsification & Caveats: Anchored Kill Criteria, **Why the Crowd Could Be Right**, Caveats & Citations (verbatim mandatory_disclosures, existing H#, EDGAR URLs/accessions, 1-line non-advisory note), 4-line footer.
<!-- SKILLOPT_TRAINABLE_END -->
