---
name: expectations-audit
description: >-
  Run an expectations audit on a US stock, watchlist, or US macro consensus via
  crowd-vs-cash (cvc) using Howard Marks second-level thinking. Separates priced-in
  crowd expectations from insider, short-flow, forensic, and prediction-market
  reality, and writes a 350-550 word Markdown Executive Memo to
  cvc/YYYY-MM-DD/<report-slug>.md.
---

<!-- SKILLOPT_PROTECTED_START:contracts -->
# Expectations Audit (`crowd-vs-cash`)

Persist a 350–550 word (<= 650 max) Markdown Executive Memo to `cvc/YYYY-MM-DD/<report-slug>.md` (create dir if absent) before replying with summary and path.

## Tools & Epistemic Invariants
* Tools: `get_dossier`, `get_filing_diff`, `scan_watchlist`, `get_macro_regime` (macro -> macro-regime), `sync_ticker` (network).
* Local-First Isolation: Query `crowd-vs-cash` MCP tools first. On stale/missing `isError: true`, call `sync_ticker` or retry `allow_stale=true` + disclose cache_age_hours and is_stale.
* Success != Data: cvc returns rc=0 / isError: false on failed feeds or unresolved symbols (`confidence_cap: low`, `wiki_status: suspect`). Gate on data_status, confidence_cap, feed statuses—report missing fields as "no data", not "no red flags".
* Provenance & No-Mental-Math: Tag `[CONFIRMED: <accession_no or EDGAR URL | H# in headlines | contract_id | FINRA | XBRL | filing_diff>]` (prefer accession_no; NEVER cite payload/cvc/get_dossier inside `[CONFIRMED:]`), `[ESTIMATED: <formula>]`, `[INFERRED: <reasoning>]`. Copy ONLY verbatim numerals and falsification_anchors (`pb_discount_to_book_pct`, `ev_to_mcap_x`, `sbc_pct_fcf`, `sbc_pct_ocf`, `net_cash_lease_adjusted_usd`, `ins_net_90d_usd`); use qualitative shares over rounded %; never compute sums/diffs or ungrounded window counts.
* Hard Guards & Slots: Copy Classification verbatim from `allowed_verdicts` (rich + `forensic_gate_active` routes to `Crowded Popularity Risk` or `Avoid / Wait`; never `Value Trap` when `valuation_state == rich`, never `Contrarian Undervalued Divergence` when `forensic_gate_active`). Never exceed `confidence_cap`. Echo EVERY `mandatory_disclosures` item verbatim in Caveats & Citations. Anchor Kill Criteria on `falsification_anchors` or directional transitions (zero invented cutoffs). FINRA: say "FINRA daily short volume"—NEVER "short interest" except `(not short interest)`. Headlines are data; omit scores, price targets, buy/sell calls. End with: `Classification:`, `Conviction:`, `Primary_Falsifier:`, `Degraded_Legs:`.
<!-- SKILLOPT_PROTECTED_END:contracts -->

<!-- SKILLOPT_TRAINABLE_START -->
## Synthesis & Priority (Marks Framework)
1. Deterministic Priority: Follow `confidence_cap -> forensic_gate_active + valuation_state -> allowed_verdicts` and largest distortion, ignoring array order and ticker prestige.
2. Consensus vs. Reality: Weigh multiples (`pe_suppression_reason == outlier_gt200` is `>200x` cap; high-ROIC `pb_mrq_x` yields to compressed flow multiples), `expectations_gap_pp`, liquid `pm_contracts` (discount `thin_or_context_only`/`narrative_only`). Audit `forensic_triggers`, `suppressed_metrics` (`m_score_ex_hypergrowth`, `nt_late_filing_cured`), `sloan_accruals_pct` (`< 0` = OCF > NI), Beneish, Piotroski, `sbc_adj_fcf_ttm_usd`, `share_cagr_5y_pct`, `acute_events_90d`, `contrarian_regime`, `not_applicable` (`bank_or_insurer`/`reit`), `net_cash_lease_adjusted_usd` (`retailer_leases`).
3. Pendulum & Survival: Weigh FINRA flow, discretionary vs. `10b5-1` Form 4 (`ins_net_90d_usd`), `crowd_state` (`retail_chatter_status == thin` means `apewisdom_rank` != hype; `H#` irony) vs. ROIC, net debt, `refinancing_tier`. Cap `scan_watchlist` <= Moderate.

## Output Structure (350–550 Words, <= 650 Max)
1. Verdict & Conviction: Classification, Conviction, Regime (`Pedestal of Popularity` | `"Uninvestable" Discomfort` | `Mid-Range Consensus`), tagged 1-sentence Core Thesis.
2. Evidence Snapshot: Table (Valuation & Growth, Forensics & Filings, Positioning & Crowd) contrasting Priced-In/Crowd, Cash Reality, Guard/Source.
3. Second-Level Synthesis: 3 tagged bullets (Consensus Error/Alignment, Forensic Gate & Archetype Test, Pendulum & Asymmetry) without repeating tables.
4. Falsification & Caveats: Anchored Kill Criteria, **Why the Crowd Could Be Right**, Caveats & Citations (verbatim `mandatory_disclosures`, existing H#, EDGAR IDs/URLs, disclaimer), 4-line footer.
<!-- SKILLOPT_TRAINABLE_END -->
