# Expectations Audit — Rust Payload Field Guide & Source Fallbacks

Load this reference when `confidence_cap != "high"`, `cap_reasons`/`degraded_sources`/`enhancers_inactive`/`not_applicable` is non-empty, `truncated == true` (or `source_errors` on `sync_ticker` / CLI JSON), or when verifying exact JSON keys and empirical flag triggers.

---

## 1. Per-Source Degradation & Fallback Matrix

| Source & JSON Path | Common Degraded / Unconfigured State | Handling & Confidence Rule |
| :--- | :--- | :--- |
| **Completeness & Gate Summary** (`confidence_cap`, `cap_reasons`, `enhancers_inactive`, `not_applicable`, `truncated`, `forensics.value_trap_gate_active`) | `confidence_cap` is `"low"` (missing/suspect valuation or SEC fundamentals, both positioning feeds missing, or `>=3` errors/degraded sources) or `"moderate"` (any secondary feed non-`ok`, degraded source, or Finnhub inactive). `forensics.value_trap_gate_active == true` fires on hard accounting/dilution/SBC-negative-FCF/refinancing/filing-keyword traps. | Never exceed `confidence_cap`. Surface `cap_reasons`, `degraded_sources`, `enhancers_inactive`, and `truncated_fields` in Caveats. Treat `value_trap_gate_active == true` as a hard block against bullish contrarian verdicts. Honor `archetype_tags` (`bank_or_insurer`, `reit`, `retailer_leases`, `saas_high_sbc`) and `not_applicable`. |
| **Finnhub** (`valuation`, `attention`, `enhancers_inactive`) | **No `FINNHUB_API_KEY`:** `"finnhub"` appears in `enhancers_inactive` and `cap_reasons`; Finnhub fields are omitted, `valuation` uses XBRL-only, and `news_status` uses `rss_local` (`thin` until 30d). **Basis:** `valuation.fcf_yield_basis` distinguishes `sec_xbrl` vs. `finnhub_equity_p_fcf`. **Truncated baseline:** `news_status: "thin"` fires when empty 3d blocks are `>=25%` of the 90d baseline with active-window mean `>=8.0`, or 90d median is `0` with active-window mean `>=5.0`. | Never call unconfigured Finnhub an outage—cite `cap_reasons` / `enhancers_inactive`. Anchor on XBRL entity multiples (`pb_mrq_x`, `fcf_yield_ttm_pct`, `ev_ebitda_ttm_x`, `ev_ebit_ttm_x`, `net_debt_mrq_usd`). Never conflate GAAP and non-GAAP EPS. |
| **SEC EDGAR** (`forensics`, `positioning.ins_*`, `filing_diffs_preview`, `get_filing_diff`) | **HTTP 403:** placeholder `SEC_USER_AGENT` (check `cvc status`). **Stale cache:** `get_dossier` / `get_filing_diff` return `isError: true` when cache exceeds `24h` market or `168h` SEC thresholds unless `allow_stale=true`. **Provenance:** every filing diff, acute event, and Form 4 summary carries a clickable `edgar_url`. | Call `sync_ticker(ticker=...)` when a read tool reports stale/missing cache. Separate `ins_disc_buys_90d_usd`/`ins_disc_sells_90d_usd` from `ins_10b5_1_sells_90d_usd` and `ins_ex_fin_sells_90d_usd`. Cite clickable `edgar_url` in `[CONFIRMED: ...]` tags. |
| **FINRA Reg SHO** (`positioning.short_*`) | **Missing (`0` rows):** OTC/ADR or CDN failure. **`thin` (`<20` trading days):** `short_90d_pctl` omitted. | Treat FINRA as relative off-exchange daily flow (~40–60% normal), not net short interest. |
| **Polymarket & Kalshi** (`positioning.pm_*`, `get_macro_regime`) | **Unlinked:** `pm_status: "missing"`. **Thin / context-only:** `max(liquidity_usd, open_interest_usd, volume_usd) < $10k`, `spread_pp` outside `0..10pp`, or `link_basis == "narrative_only"` → `thin_or_context_only: true` (`pm_status: "thin"` when no primary-eligible contract exists). **Scales:** `yes_prob_pct` and `delta_7d_pp` use `0..100`%. | Check `relation` (`bullish`/`bearish`/`macro`), `link_basis`, and `thin_or_context_only` before treating `yes_prob_pct` as a primary signal. Use `cvc search-markets` + `cvc link` for CLI discovery. |
| **Wikipedia** (`attention.wiki_*`) | **`suspect`:** redirect/generic/non-company page; `wiki_90d_pctl` omitted. | If `wiki_status != "ok"`, update slug via `cvc watch update <SYMBOL> --wiki-slug <SLUG>`. Cross-check spikes against `untrusted_text` `H#` headlines. |
| **News Velocity & Headlines** (`attention.news_*`, `untrusted_text`) | **`thin` (`<30d` or `truncated_baseline`):** `news_vel_90d_pctl` omitted. | Never interpret omitted percentiles as spikes. On `thin` velocity, use `news_3d_count` and `untrusted_text` `H#` qualitatively. |
| **ApeWisdom** (`attention.apewisdom_*`) | **`apewisdom_status`:** `"ranked"` (in top-200), `"not_in_top_200"` (`apewisdom_rank` omitted; `apewisdom_mentions_24h` is `0` or omitted), or `"unavailable"` (feed missing/failed). | Distinguish quietness (`"not_in_top_200"`, `0` mentions → no meme crowding) from outage (`"unavailable"` / `degraded_sources`). `apewisdom_rank` is inverted (`1` = hottest). |

---

## 2. Flat MCP Key Map (`get_dossier`)

* **Header & Provenance:** `symbol`, `name`, `cik`, `issuer_class`, `archetype_tags`, `as_of_utc`, `cache_age_hours`, `is_stale`, `last_synced_accession`, `last_synced_edgar_url`, `triage_bucket`, `confidence_cap`, `cap_reasons`, `enhancers_inactive`, `empirical_flags`, `contrarian_regime`, `not_applicable`, `degraded_sources`, `truncated`, `truncated_fields`.
* **Valuation & Consensus:** `valuation.{price_usd, market_cap_usd, enterprise_value_usd, net_debt_mrq_usd, net_cash_pct_mcap, operating_lease_mrq_usd, pe_ttm_x, pe_5y_pctl, forward_pe_x, pb_mrq_x, pb_5y_pctl, ev_ebitda_ttm_x, ev_ebitda_5y_pctl, ev_ebit_ttm_x, fcf_yield_ttm_pct, fcf_yield_basis, operating_margin_ttm_pct, gross_buyback_yield_ttm_pct, analyst_buy_pct, analyst_count, eps_rev_30d_pct, next_earnings_date, rev_latest_q_usd, rev_yoy_pct, eps_diluted_latest_q_usd}`.
* **Forensics & Filing Diffs:** `forensics.{value_trap_gate_active, value_trap_signals, filing_diff_risk_keywords, max_filing_jaccard_churn, ocf_ttm_usd, capex_ttm_usd, fcf_ttm_usd, sbc_ttm_usd, sbc_adj_fcf_ttm_usd, share_cagr_5y_pct, sloan_accruals_pct, piotroski_score_9, beneish_m_score, roic_5y_median_pct, implied_fcf_cagr_pct, realized_fcf_cagr_5y_pct, expectations_gap_pp, refinancing_tier, hy_oas_bps, operating_lease_pct_debt, xbrl_edgar_url, acute_events_90d}`, plus `get_filing_diff` for full `diffs[*].{excerpt, thesis_drift_excerpt, edgar_url, prev_edgar_url}`.
* **Positioning & Attention:** `positioning.{short_10d_avg_pct, short_90d_pctl, ins_disc_buys_90d_usd, ins_disc_sells_90d_usd, ins_10b5_1_sells_90d_usd, ins_ex_fin_sells_90d_usd, ins_notable, pm_contracts[*].{venue, contract_id, title, relation, link_basis, thin_or_context_only, yes_prob_pct, delta_7d_pp, url}}`, `attention.{wiki_status, wiki_90d_pctl, wiki_7d_vs_90d_x, news_status, news_vel_90d_pctl, news_3d_count, apewisdom_status, apewisdom_rank, apewisdom_mentions_24h}`, `untrusted_text`.

---

## 3. Deterministic `empirical_flags` Reference (39 Factual Flags)

All flags are sample-guarded per-source factual triggers (never weighted scores). Thresholds match the literal constants in `src/stats/flags.rs` (enforced by parity test).

Attention (4):
* `wiki_attention_spike` — >=90th percentile or >=1.75x median 7d/90d views, corroborated by financial co-movement or financial article edits.
* `news_volume_spike` — >=4 unique clusters, >=2 publishers, >=95th percentile, and `log_mad_z` >=2.5 or `poisson_tail_p` <=0.005.
* `news_narrative_spike_no_catalyst` — volume spike with `catalyst_share_pct` <40%.
* `retail_chatter_spike` — >=90th percentile with `mentions_24h` >=5, or rank <=25 with a >=2x 24h mention surge over max(prev, 10).

Positioning (7):
* `finra_short_top_decile` — FINRA short-volume 90d percentile >=90.
* `finra_short_bottom_decile` — FINRA short-volume 90d percentile <=10.
* `insider_cluster_buying` — >=2 distinct discretionary buyers in the 90d window.
* `insider_heavy_selling` — >=3 non-plan sell transactions and 0 discretionary buys; suppressed when the 30d trade window closed >14 days before the reference date or when sales are majority exercise-financed.
* `insider_exercise_financed_selling` — exercise-financed sells are >=50% of discretionary sell dollars across >=2 transactions.
* `form_144_supply_cluster` — >=2 Form 144 planned insider sale notices filed within the trailing 90 days.
* `odds_sharp_move` — absolute 7d probability delta >=10pp on a linked prediction market.

Forensic fundamentals (17):
* `sloan_accruals_high` — `sloan_accruals_pct >= 10.0` (0..100 MCP percentage scale; 0.10 underlying accrual ratio).
* `sloan_accruals_elevated` — `sloan_accruals_pct >= 5.0` and `< 10.0` (0.05..0.10 underlying accrual ratio).
* `beneish_m_manipulation_window` — Beneish M-Score > -1.49.
* `beneish_m_grey_zone` — Beneish M-Score > -1.78 and <= -1.49.
* `piotroski_weak` — F-Score <=3 on a complete 9-of-9 profile, or an incomplete profile whose best case stays <=3.
* `high_sbc_burn` — SBC >=50% of OCF, or >=15% of revenue, or (cash-burning) SBC >=50% of burn magnitude.
* `shrine_dilution` — 5y diluted-share CAGR >=5%.
* `ar_outpacing_revenue` — receivables growth minus revenue growth >=10pp.
* `inventory_outpacing_revenue` — inventory growth minus revenue growth >=10pp.
* `compounding_moat` — ROIC 5y median >=15%.
* `buyback_mirage` — gross TTM share repurchases >0 while diluted share count failed to shrink YoY (or SBC >=75% of gross buybacks).
* `uncovered_payout` — common dividends paid exceed SBC-adjusted FCF (or FFO proxy for REITs; inapplicable to banks).
* `refinancing_cliff` — trailing interest coverage >=2.5x drops below 1.75x (or incremental interest >25% of FCF) when repricing near-term debt to benchmark Treasury + OAS; inapplicable to banks.
* `sec_acute_distress_shock` — trailing 90-day SEC submissions contain 8-K Item 4.01 (auditor change), 4.02 (non-reliance/restatement), 2.04 (debt acceleration), or late-filing NT 10-K/10-Q.
* `sec_debt_obligation_event` — trailing 90-day SEC submissions contain 8-K Item 2.03 (new direct financial obligation or off-balance-sheet commitment).
* `contrarian_neglect` — compressed valuation or depressed consensus with intact cash-conversion/accrual forensics, zero 90-day acute SEC distress shocks, and muted retail chatter (mutually exclusive with `crowded_value_trap`).
* `crowded_value_trap` — compressed valuation or >=20% drawdown with elevated retail attention and >=1 fundamental disconfirmation leg (deteriorating forensics, negative EPS revisions, discretionary insider selling / Form 144 cluster, or acute SEC debt/accounting shock; mutually exclusive with `contrarian_neglect`).

Consensus & Valuation (11):
* `analyst_crowded_buy` — buy_pct >=85% (>=5 analysts).
* `analyst_crowded_sell_or_hold` — buy_pct <=25% (>=5 analysts).
* `valuation_pe_bottom_quintile_5y` — P/E <=20th 5y percentile.
* `valuation_pe_top_quintile_5y` — P/E >=80th 5y percentile.
* `valuation_pb_bottom_quintile_5y` — P/B <=20th 5y percentile.
* `valuation_pb_top_quintile_5y` — P/B >=80th 5y percentile.
* `valuation_ev_ebitda_bottom_quintile_5y` — EV/EBITDA <=20th 5y percentile.
* `valuation_ev_ebitda_top_quintile_5y` — EV/EBITDA >=80th 5y percentile.
* `valuation_dislocation_positive_revisions` — any bottom quintile and `rev_30d` >= +2%.
* `valuation_cheap_falling_estimates` — any bottom quintile and `rev_30d` <= -3% or `rev_90d` <= -5%, suppressed if `rev_30d` >= +2%.
* `valuation_rich_falling_estimates` — any top quintile and falling revisions, suppressed if `rev_30d` >= +2%.
