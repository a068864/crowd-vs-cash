use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::{Value, json};

use crate::db::repo::{InsiderTxRecord, edgar_filing_index_url, prediction_market_url};
use crate::service::{DegradedSource, TickerDossier, UntrustedTextBlock};
use crate::stats::{
    AcuteSecEventSummary, ContrarianRegime, CrowdState, EmpiricalFlagInputs, ForensicTrigger,
    InsiderRegime, IssuerClass, MetricValue, NtFilingState, RefinancingTier, RegimeThresholds,
    ValuationState, classify_crowd, classify_valuation_with_forensics, has_cheap_valuation_anchor,
    is_cash_generative_compounder, round2,
};

use super::{
    MAX_SUMMARY_PAYLOAD_BYTES, common_disclosures_prefix, enum_snake, fits_budget, is_false,
    mark_truncated, push_truncated_disclosure,
};

#[derive(Debug, Serialize)]
pub(super) struct McpTickerDossier {
    pub(super) symbol: String,
    pub(super) name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) cik: Option<String>,
    pub(super) issuer_class: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) archetype_tags: Vec<String>,
    pub(super) as_of_utc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) cache_age_hours: Option<f64>,
    pub(super) is_stale: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) last_synced_accession: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) last_synced_edgar_url: Option<String>,
    pub(super) triage_bucket: String,
    pub(super) confidence_cap: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) cap_reasons: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) enhancers_inactive: Vec<String>,
    pub(super) empirical_flags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) contrarian_regime: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) valuation_state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) crowd_state: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) not_applicable: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) quarantined_metrics: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) allowed_verdicts: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) mandatory_disclosures: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) falsification_anchors: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) valuation: Option<McpValuation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) forensics: Option<McpForensics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) positioning: Option<McpPositioning>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) attention: Option<McpAttention>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) filing_diffs_preview: Vec<McpFilingDiffPreview>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) recent_filings: Vec<McpRecentFiling>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) changes_since_last_scan: Option<McpSnapshotDiffCompact>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) degraded_sources: Vec<DegradedSource>,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) truncated: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) truncated_fields: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) untrusted_text: Option<UntrustedTextBlock>,
}

#[derive(Debug, Serialize)]
pub(super) struct McpValuation {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) price_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) market_cap_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) enterprise_value_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) net_debt_mrq_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) net_cash_pct_mcap: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) operating_lease_mrq_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) net_cash_lease_adjusted_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pe_ttm_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pe_ttm_display: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) earnings_yield_ttm_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pe_suppression_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pe_5y_pctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) forward_pe_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pb_mrq_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pb_discount_to_book_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pb_5y_pctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ev_ebitda_ttm_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ev_ebitda_5y_pctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ev_ebit_ttm_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ev_to_mcap_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) fcf_yield_ttm_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) fcf_yield_basis: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) operating_margin_ttm_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) gross_buyback_yield_ttm_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) analyst_buy_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) analyst_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) eps_rev_30d_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) next_earnings_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) rev_latest_q_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) rev_yoy_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) eps_diluted_latest_q_usd: Option<f64>,
}

#[derive(Debug, Serialize)]
pub(super) struct McpForensics {
    pub(super) forensic_gate_active: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) forensic_triggers: Vec<ForensicTrigger>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) filing_diff_risk_keywords: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) max_filing_jaccard_churn: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ocf_ttm_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) capex_ttm_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) fcf_ttm_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) sbc_ttm_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) sbc_adj_fcf_ttm_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) sbc_pct_rev: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) sbc_pct_ocf: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) sbc_pct_fcf: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) share_cagr_5y_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) net_share_chg_5y_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) buybacks_5y_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) sloan_accruals_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) piotroski_score_9: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) piotroski_available_components: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) beneish_m_score: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) m_score_ex_hypergrowth: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ar_vs_rev_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) inv_vs_rev_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) roic_5y_median_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) roiic_3y_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) implied_fcf_cagr_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) realized_fcf_cagr_5y_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) expectations_gap_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) net_shareholder_yield_ttm_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) buyback_mirage: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) uncovered_payout: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) refinancing_tier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) interest_cov_ttm_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) hy_oas_bps: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) st_debt_pct_total_debt: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) operating_lease_pct_debt: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ttm_period_end: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ttm_period_basis: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) fy_period_end: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) xbrl_edgar_url: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) acute_events_90d: Vec<McpAcuteEvent>,
}

#[derive(Debug, Serialize)]
pub(super) struct McpAcuteEvent {
    pub(super) form: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) item_code: Option<String>,
    pub(super) filing_date: String,
    pub(super) accession_no: String,
    pub(super) is_distress_shock: bool,
    pub(super) label: String,
    #[serde(skip_serializing_if = "NtFilingState::is_none")]
    pub(super) nt_filing_state: NtFilingState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) cure_annotation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) edgar_url: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct McpPositioning {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) short_10d_avg_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) short_90d_pctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) short_as_of: Option<String>,
    pub(super) ins_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ins_disc_buys_90d_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ins_disc_buys_30d_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ins_disc_sells_90d_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ins_10b5_1_sells_90d_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ins_ex_fin_sells_90d_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ins_net_90d_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ins_regime: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ins_latest_accession: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ins_latest_edgar_url: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) ins_notable: Vec<McpNotableInsider>,
    pub(super) pm_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pm_max_delta_7d_pp: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) pm_contracts: Vec<McpContractSummary>,
}

#[derive(Debug, Serialize)]
pub(super) struct McpNotableInsider {
    pub(super) date: String,
    pub(super) insider: String,
    pub(super) title: String,
    pub(super) code: String,
    pub(super) usd: f64,
    pub(super) is_10b5_1: bool,
    pub(super) accession_no: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) edgar_url: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct McpContractSummary {
    pub(super) venue: String,
    pub(super) contract_id: String,
    pub(super) title: String,
    pub(super) relation: String,
    pub(super) link_basis: String,
    pub(super) thin_or_context_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) yes_prob_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) delta_7d_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) url: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct McpAttention {
    pub(super) wiki_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) wiki_90d_pctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) wiki_7d_vs_90d_x: Option<f64>,
    pub(super) news_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) news_vel_90d_pctl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) news_3d_count: Option<usize>,
    pub(super) apewisdom_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) apewisdom_rank: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) apewisdom_mentions_24h: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) retail_chatter_status: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct McpFilingDiffPreview {
    pub(super) form: String,
    pub(super) item_code: String,
    pub(super) filing_date: String,
    pub(super) accession_no: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) jaccard_churn: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) risk_keywords: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) edgar_url: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct McpRecentFiling {
    pub(super) date: String,
    pub(super) summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) edgar_url: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct McpSnapshotDiffCompact {
    pub(super) baseline_date: String,
    pub(super) current_date: String,
    pub(super) severity: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) added_flags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) removed_flags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) top_moves: Vec<Value>,
}

pub(super) fn empty_uncached_dossier(symbol: String, as_of_utc: String) -> McpTickerDossier {
    McpTickerDossier {
        symbol: symbol.clone(),
        name: symbol,
        cik: None,
        issuer_class: "general_corporate".to_string(),
        archetype_tags: Vec::new(),
        as_of_utc,
        cache_age_hours: None,
        is_stale: true,
        last_synced_accession: None,
        last_synced_edgar_url: None,
        triage_bucket: "quiet_thesis_intact".to_string(),
        confidence_cap: "low".to_string(),
        cap_reasons: vec!["ticker_not_cached".to_string()],
        enhancers_inactive: Vec::new(),
        empirical_flags: Vec::new(),
        contrarian_regime: None,
        valuation_state: None,
        crowd_state: None,
        not_applicable: Vec::new(),
        quarantined_metrics: Vec::new(),
        allowed_verdicts: Vec::new(),
        mandatory_disclosures: vec![
            "confidence_cap=low".to_string(),
            "cap_reasons=ticker_not_cached".to_string(),
        ],
        falsification_anchors: Vec::new(),
        valuation: None,
        forensics: None,
        positioning: None,
        attention: None,
        filing_diffs_preview: Vec::new(),
        recent_filings: Vec::new(),
        changes_since_last_scan: None,
        degraded_sources: Vec::new(),
        truncated: false,
        truncated_fields: Vec::new(),
        untrusted_text: None,
    }
}

fn metric_provenance_url<T>(mv: &MetricValue<T>) -> Option<String> {
    match mv {
        MetricValue::Computed {
            provenance: Some(p),
            ..
        } if !p.edgar_url.is_empty() => Some(p.edgar_url.clone()),
        _ => None,
    }
}

fn metric_provenance_period_end<T>(mv: &MetricValue<T>) -> Option<String> {
    match mv {
        MetricValue::Computed {
            provenance: Some(p),
            ..
        } if !p.period_end.is_empty() => Some(p.period_end.clone()),
        _ => None,
    }
}

pub(super) fn resolve_allowed_verdicts(
    forensic_gate_active: bool,
    valuation_state: ValuationState,
    crowd_state: CrowdState,
    contrarian_regime: Option<ContrarianRegime>,
    has_cheap_anchor: bool,
    is_compounder: bool,
) -> Vec<String> {
    let is_contested_compounder = matches!(
        contrarian_regime,
        Some(ContrarianRegime::ContestedCompounder | ContrarianRegime::CrowdedContestedCompounder)
    ) || is_compounder;

    if forensic_gate_active {
        match valuation_state {
            ValuationState::Cheap => {
                if is_contested_compounder {
                    vec![
                        "Avoid / Wait".to_string(),
                        "Consensus Aligned — No Edge".to_string(),
                        "Value Trap".to_string(),
                    ]
                } else {
                    vec!["Value Trap".to_string()]
                }
            }
            ValuationState::Rich => {
                let strict_crowded = match contrarian_regime {
                    Some(ContrarianRegime::CrowdedRichDivergence) => true,
                    Some(_) => false,
                    None => crowd_state == CrowdState::Elevated,
                };
                if strict_crowded {
                    vec!["Crowded Popularity Risk".to_string()]
                } else {
                    vec![
                        "Crowded Popularity Risk".to_string(),
                        "Avoid / Wait".to_string(),
                    ]
                }
            }
            ValuationState::Neutral => {
                if has_cheap_anchor {
                    if is_contested_compounder {
                        vec![
                            "Avoid / Wait".to_string(),
                            "Consensus Aligned — No Edge".to_string(),
                            "Value Trap".to_string(),
                        ]
                    } else {
                        vec!["Value Trap".to_string(), "Avoid / Wait".to_string()]
                    }
                } else {
                    vec!["Avoid / Wait".to_string()]
                }
            }
            ValuationState::Unobservable => vec![
                "Avoid / Wait".to_string(),
                "Consensus Aligned — No Edge".to_string(),
            ],
        }
    } else {
        match valuation_state {
            ValuationState::Rich => vec![
                "Crowded Popularity Risk".to_string(),
                "Consensus Aligned — No Edge".to_string(),
                "Avoid / Wait".to_string(),
            ],
            ValuationState::Cheap => match contrarian_regime {
                Some(
                    ContrarianRegime::ContestedCompounder
                    | ContrarianRegime::CrowdedContestedCompounder,
                ) => vec![
                    "Avoid / Wait".to_string(),
                    "Consensus Aligned — No Edge".to_string(),
                    "Value Trap".to_string(),
                ],
                Some(ContrarianRegime::ValueTrap | ContrarianRegime::CrowdedValueTrap) => vec![
                    "Value Trap".to_string(),
                    "Avoid / Wait".to_string(),
                    "Consensus Aligned — No Edge".to_string(),
                ],
                _ => vec![
                    "Contrarian Undervalued Divergence".to_string(),
                    "Consensus Aligned — No Edge".to_string(),
                    "Avoid / Wait".to_string(),
                    "Crowded Popularity Risk".to_string(),
                    "Value Trap".to_string(),
                ],
            },
            ValuationState::Neutral => vec![
                "Consensus Aligned — No Edge".to_string(),
                "Avoid / Wait".to_string(),
                "Contrarian Undervalued Divergence".to_string(),
                "Crowded Popularity Risk".to_string(),
                "Value Trap".to_string(),
            ],
            ValuationState::Unobservable => vec![
                "Consensus Aligned — No Edge".to_string(),
                "Avoid / Wait".to_string(),
            ],
        }
    }
}

pub(super) fn build_dossier_falsification_anchors(
    forensic_gate_active: bool,
    valuation_state: ValuationState,
    contrarian_regime: Option<ContrarianRegime>,
    ins_available: bool,
    ins_regime: InsiderRegime,
    sbc_adj_fcf_ttm_usd: Option<f64>,
    refinancing_tier: Option<RefinancingTier>,
) -> Vec<String> {
    let is_defensive_prior = forensic_gate_active
        || valuation_state == ValuationState::Rich
        || matches!(
            contrarian_regime,
            Some(
                ContrarianRegime::ValueTrap
                    | ContrarianRegime::CrowdedValueTrap
                    | ContrarianRegime::ContestedCompounder
                    | ContrarianRegime::CrowdedContestedCompounder
                    | ContrarianRegime::CrowdedRichDivergence
                    | ContrarianRegime::RichMultipleDivergence
                    | ContrarianRegime::FundamentalDeterioration
            )
        );

    let mut anchors = Vec::with_capacity(4);
    if forensic_gate_active {
        anchors.push("forensic_gate_active=false".to_string());
    } else {
        anchors.push("forensic_gate_active=true".to_string());
    }
    if ins_available {
        let ins_anchor = match ins_regime {
            InsiderRegime::ClusteredSelling => "ins_regime=net_buying",
            InsiderRegime::NetBuying => "ins_regime=clustered_selling",
            InsiderRegime::Quiet | InsiderRegime::Mixed => {
                if is_defensive_prior {
                    "ins_regime=net_buying"
                } else {
                    "ins_regime=clustered_selling"
                }
            }
        };
        anchors.push(ins_anchor.to_string());
    }
    if let Some(fcf) = sbc_adj_fcf_ttm_usd.filter(|v| v.is_finite()) {
        if fcf <= 0.0 {
            anchors.push("sbc_adj_fcf_ttm_usd>0".to_string());
        } else {
            anchors.push("sbc_adj_fcf_ttm_usd<=0".to_string());
        }
    }
    if let Some(tier) = refinancing_tier {
        if tier == RefinancingTier::Stressed {
            anchors.push("refinancing_tier=comfortable".to_string());
        } else {
            anchors.push("refinancing_tier=stressed".to_string());
        }
    }
    anchors
}

pub(super) fn project_acute_event(e: AcuteSecEventSummary) -> McpAcuteEvent {
    McpAcuteEvent {
        form: e.form,
        item_code: e.item_code,
        filing_date: e.filing_date,
        accession_no: e.accession_no,
        is_distress_shock: e.is_distress_shock,
        label: e.label,
        nt_filing_state: e.nt_filing_state,
        cure_annotation: e.cure_annotation,
        edgar_url: e.edgar_url,
    }
}

fn pick_notable_insiders(
    txs: &[InsiderTxRecord],
    cik: Option<&str>,
    limit: usize,
) -> Vec<McpNotableInsider> {
    let mut ranked: Vec<(u8, &InsiderTxRecord)> = txs
        .iter()
        .filter(|t| t.is_corporate_insider && (t.tx_code == "P" || t.tx_code == "S"))
        .map(|t| {
            let tier = match (t.tx_code.as_str(), t.is_10b5_1) {
                ("P", false) => 0,
                ("S", false) => 1,
                ("S", true) => 2,
                _ => 3,
            };
            (tier, t)
        })
        .collect();
    ranked.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.usd_value.total_cmp(&a.1.usd_value))
            .then_with(|| b.1.trade_date.cmp(&a.1.trade_date))
    });
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, t)| McpNotableInsider {
            date: t.trade_date.clone(),
            insider: t.insider_name.clone(),
            title: t.insider_title.clone(),
            code: t.tx_code.clone(),
            usd: round2(t.usd_value),
            is_10b5_1: t.is_10b5_1,
            accession_no: t.accession_no.clone(),
            edgar_url: edgar_filing_index_url(cik, &t.accession_no),
        })
        .collect()
}

pub(super) fn project_mcp_dossier(
    dossier: TickerDossier,
    txs: &[InsiderTxRecord],
    ttm_ebit_usd: Option<f64>,
    cache_age_hours: Option<f64>,
    is_stale: bool,
    last_synced_accession: Option<String>,
    section: &str,
) -> McpTickerDossier {
    let cik = dossier.cik.clone();
    let issuer_class = dossier.fundamental_context.issuer_class;
    let last_synced_edgar_url = last_synced_accession
        .as_deref()
        .and_then(|acc| edgar_filing_index_url(cik.as_deref(), acc));

    let mut not_applicable_set = BTreeSet::new();
    let mut not_applicable = Vec::new();
    let mut quarantined_set = BTreeSet::new();
    let mut quarantined_metrics = Vec::new();
    for sm in &dossier
        .fundamental_context
        .forensic_summary
        .suppressed_metrics
    {
        let entry = format!("{}: {}", sm.metric, sm.reason);
        if sm.is_data_quality_quarantine() {
            if quarantined_set.insert(entry.clone()) {
                quarantined_metrics.push(entry);
            }
        } else if not_applicable_set.insert(entry.clone()) {
            not_applicable.push(entry);
        }
    }
    for sm in &dossier.market_context.valuation.suppressed_multiples {
        if sm.is_data_quality_quarantine() {
            let entry = format!("{}: {}", sm.metric, sm.reason);
            if quarantined_set.insert(entry.clone()) {
                quarantined_metrics.push(entry);
            }
        }
    }

    let val = &dossier.market_context.valuation;
    let net_debt_mrq_usd = if val.enterprise_value_usd.is_none() {
        if issuer_class == IssuerClass::BankOrInsurer {
            let entry = format!(
                "valuation.net_debt_mrq_usd: not meaningful for {} issuers",
                issuer_class.as_str()
            );
            if not_applicable_set.insert(entry.clone()) {
                not_applicable.push(entry);
            }
        }
        None
    } else {
        val.ev_components
            .as_ref()
            .and_then(|ev| match (ev.total_debt_usd, ev.cash_st_inv_usd) {
                (Some(debt), Some(cash)) if debt.is_finite() && cash.is_finite() => {
                    Some(round2(debt - cash))
                }
                _ => None,
            })
    };
    let operating_lease_mrq_usd = val
        .ev_components
        .as_ref()
        .and_then(|ev| ev.operating_lease_liability_usd);
    let net_cash_lease_adjusted_usd = if dossier
        .fundamental_context
        .forensic_summary
        .archetype_tags
        .iter()
        .any(|t| t == "retailer_leases")
    {
        match (net_debt_mrq_usd, operating_lease_mrq_usd) {
            (Some(nd), Some(lease)) if nd.is_finite() && lease.is_finite() => {
                Some(round2(-(nd + lease)))
            }
            _ => None,
        }
    } else {
        None
    };

    let ev_ebitda_suppressed = val
        .suppressed_multiples
        .iter()
        .find(|m| m.metric == "ev_ebitda");
    let ev_ebit_ttm_x = if issuer_class != IssuerClass::GeneralCorporate {
        let entry = format!(
            "valuation.ev_ebit_ttm_x: not meaningful for {} issuers",
            issuer_class.as_str()
        );
        if not_applicable_set.insert(entry.clone()) {
            not_applicable.push(entry);
        }
        None
    } else if let Some(sm) = ev_ebitda_suppressed {
        if sm.reason.contains("financial/REIT") {
            let entry = "valuation.ev_ebit_ttm_x: financial/REIT sector excluded from EV multiples"
                .to_string();
            if not_applicable_set.insert(entry.clone()) {
                not_applicable.push(entry);
            }
        }
        None
    } else {
        match (val.enterprise_value_usd, ttm_ebit_usd) {
            (Some(ev), Some(ebit))
                if ev.is_finite() && ebit.is_finite() && ev > 0.0 && ebit > 0.0 =>
            {
                let ratio = round2(ev / ebit);
                ratio.is_finite().then_some(ratio)
            }
            _ => None,
        }
    };

    let want_all = section == "all";
    let want_summary = section == "summary";
    let want_val = want_all || want_summary || section == "valuation";
    let want_for = want_all || want_summary || section == "forensics";
    let want_pos = want_all || want_summary || section == "positioning";
    let want_att = want_all || want_summary || section == "attention";
    let want_diff = want_all || want_summary || section == "diff";

    let valuation = want_val.then(|| McpValuation {
        price_usd: dossier.market_context.quote.price_usd,
        market_cap_usd: val.market_cap_usd,
        enterprise_value_usd: val.enterprise_value_usd,
        net_debt_mrq_usd,
        net_cash_pct_mcap: val.net_cash_pct_mcap,
        operating_lease_mrq_usd,
        net_cash_lease_adjusted_usd,
        pe_ttm_x: val.pe_ttm,
        pe_ttm_display: val.pe_ttm_display.clone(),
        earnings_yield_ttm_pct: val.earnings_yield_ttm_pct,
        pe_suppression_reason: val.pe_suppression_reason.map(|r| enum_snake(&r)),
        pe_5y_pctl: val.pe_ttm_5y_pctl,
        forward_pe_x: val.forward_pe,
        pb_mrq_x: val.pb,
        pb_discount_to_book_pct: val
            .pb
            .filter(|p| p.is_finite() && *p > 0.0 && *p < 1.0)
            .map(|p| round2((1.0 - p) * 100.0)),
        pb_5y_pctl: val.pb_5y_pctl,
        ev_ebitda_ttm_x: val.ev_ebitda,
        ev_ebitda_5y_pctl: val.ev_ebitda_5y_pctl,
        ev_ebit_ttm_x,
        ev_to_mcap_x: match (val.enterprise_value_usd, val.market_cap_usd) {
            (Some(ev), Some(mc)) if ev.is_finite() && mc.is_finite() && ev > 0.0 && mc > 0.0 => {
                let ratio = round2(ev / mc);
                ratio.is_finite().then_some(ratio)
            }
            _ => None,
        },
        fcf_yield_ttm_pct: val.fcf_yield_pct,
        fcf_yield_basis: val.fcf_yield_basis.clone(),
        operating_margin_ttm_pct: val.operating_margin_ttm_pct,
        gross_buyback_yield_ttm_pct: val.gross_buyback_yield_pct,
        analyst_buy_pct: dossier.market_context.analyst_ratings.buy_pct,
        analyst_count: dossier.market_context.analyst_ratings.total_analysts,
        eps_rev_30d_pct: dossier.market_context.eps_revisions.rev_30d_pct,
        next_earnings_date: dossier
            .market_context
            .earnings
            .upcoming
            .as_ref()
            .map(|u| u.date.clone()),
        rev_latest_q_usd: dossier
            .market_context
            .sec_fundamentals
            .latest_quarterly_revenue_usd,
        rev_yoy_pct: dossier
            .market_context
            .sec_fundamentals
            .yoy_revenue_growth_pct,
        eps_diluted_latest_q_usd: dossier
            .market_context
            .sec_fundamentals
            .latest_quarterly_eps_diluted_usd,
    });

    let f_ctx = &dossier.fundamental_context;
    let forensics = want_for.then(|| {
        let sbc = f_ctx.forensics.sbc_fcf.as_value();
        let dil = f_ctx.forensics.dilution.as_value();
        let sloan = f_ctx.forensics.sloan_accruals.as_value();
        let pio = f_ctx.forensics.piotroski.as_value();
        let ben = f_ctx.forensics.beneish.as_value();
        let wc = f_ctx.forensics.working_capital_divergence.as_value();
        let roic = f_ctx.forensics.roic.as_value();
        let exp = f_ctx.expectations.as_value();
        let sy = f_ctx.capital.shareholder_yield.as_value();
        let refi = f_ctx.capital.refinancing.as_value();
        let cliff = f_ctx.forensics.refinancing_cliff.as_value();
        let xbrl_edgar_url = metric_provenance_url(&f_ctx.forensics.sbc_fcf)
            .or_else(|| metric_provenance_url(&f_ctx.forensics.dilution))
            .or_else(|| metric_provenance_url(&f_ctx.forensics.piotroski))
            .or_else(|| metric_provenance_url(&f_ctx.forensics.beneish))
            .or_else(|| metric_provenance_url(&f_ctx.forensics.sloan_accruals))
            .or_else(|| metric_provenance_url(&f_ctx.forensics.roic))
            .or_else(|| metric_provenance_url(&f_ctx.forensics.working_capital_divergence))
            .or_else(|| metric_provenance_url(&f_ctx.forensics.refinancing_cliff))
            .or_else(|| metric_provenance_url(&f_ctx.capital.shareholder_yield))
            .or_else(|| metric_provenance_url(&f_ctx.capital.refinancing));
        let ttm_period_end = metric_provenance_period_end(&f_ctx.forensics.sbc_fcf);
        let ttm_period_basis = sbc.map(|s| enum_snake(&s.period_basis));
        let fy_period_end = pio
            .and_then(|p| (!p.latest_period_end.is_empty()).then(|| p.latest_period_end.clone()))
            .or_else(|| metric_provenance_period_end(&f_ctx.forensics.beneish))
            .or_else(|| metric_provenance_period_end(&f_ctx.forensics.sloan_accruals))
            .or_else(|| metric_provenance_period_end(&f_ctx.forensics.roic))
            .or_else(|| metric_provenance_period_end(&f_ctx.forensics.dilution));

        McpForensics {
            forensic_gate_active: f_ctx.forensic_summary.forensic_gate_active,
            forensic_triggers: f_ctx.forensic_summary.forensic_triggers.clone(),
            filing_diff_risk_keywords: f_ctx.forensic_summary.filing_diff_risk_keywords.clone(),
            max_filing_jaccard_churn: f_ctx.forensic_summary.max_filing_jaccard_churn,
            ocf_ttm_usd: sbc.map(|s| s.ocf_ttm_usd),
            capex_ttm_usd: sbc.map(|s| s.capex_ttm_usd),
            fcf_ttm_usd: sbc.map(|s| s.fcf_ttm_usd),
            sbc_ttm_usd: sbc.map(|s| s.sbc_ttm_usd),
            sbc_adj_fcf_ttm_usd: sbc.map(|s| s.sbc_adjusted_fcf_ttm_usd),
            sbc_pct_rev: sbc.map(|s| s.sbc_pct_revenue),
            sbc_pct_ocf: sbc.and_then(|s| s.sbc_pct_ocf),
            sbc_pct_fcf: sbc.and_then(|s| {
                if s.fcf_ttm_usd.is_finite() && s.fcf_ttm_usd > 0.0 && s.sbc_ttm_usd.is_finite() {
                    let pct = round2((s.sbc_ttm_usd / s.fcf_ttm_usd) * 100.0);
                    pct.is_finite().then_some(pct)
                } else {
                    None
                }
            }),
            share_cagr_5y_pct: dil.and_then(|d| d.diluted_share_cagr_5y_pct),
            net_share_chg_5y_pct: dil.and_then(|d| d.net_share_change_5y_pct),
            buybacks_5y_usd: dil.and_then(|d| d.gross_buybacks_5y_usd),
            sloan_accruals_pct: sloan.map(|s| s.ratio_pct),
            piotroski_score_9: pio.map(|p| p.score),
            piotroski_available_components: pio.map(|p| p.available_components),
            beneish_m_score: ben.and_then(|b| b.m_score),
            m_score_ex_hypergrowth: ben.and_then(|b| b.m_score_ex_hypergrowth),
            ar_vs_rev_pp: wc.map(|w| w.ar_stretch_pct),
            inv_vs_rev_pp: wc.and_then(|w| w.inventory_stretch_vs_revenue_pct),
            roic_5y_median_pct: roic.and_then(|r| r.roic_5y_median_pct),
            roiic_3y_pct: roic.and_then(|r| r.roiic_3y_pct),
            implied_fcf_cagr_pct: exp.and_then(|e| e.base_implied_fcf_cagr_pct),
            realized_fcf_cagr_5y_pct: exp.and_then(|e| e.historical_fcf_cagr_5y_pct),
            expectations_gap_pp: exp.and_then(|e| e.expectations_gap_pp),
            net_shareholder_yield_ttm_pct: sy.and_then(|s| s.net_shareholder_yield_pct),
            buyback_mirage: sy.map(|s| s.buyback_mirage),
            uncovered_payout: sy.map(|s| s.uncovered_payout),
            refinancing_tier: refi.map(|r| enum_snake(&r.tier)),
            interest_cov_ttm_x: refi.and_then(|r| r.interest_coverage),
            hy_oas_bps: refi
                .and_then(|r| r.hy_oas_pct)
                .map(|pct| round1(pct * 100.0)),
            st_debt_pct_total_debt: cliff.map(|c| c.near_term_debt_share_pct),
            operating_lease_pct_debt: f_ctx.forensic_summary.operating_lease_pct_debt,
            ttm_period_end,
            ttm_period_basis,
            fy_period_end,
            xbrl_edgar_url,
            acute_events_90d: f_ctx
                .forensics
                .acute_sec_events_90d
                .iter()
                .take(5)
                .cloned()
                .map(project_acute_event)
                .collect(),
        }
    });

    let positioning = want_pos.then(|| {
        let pm_contracts = dossier
            .prediction_markets
            .contracts
            .as_ref()
            .map(|tbl| {
                tbl.rows
                    .iter()
                    .take(3)
                    .map(|row| {
                        let raw_venue = tbl
                            .cell(row, "venue")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let contract_id = tbl
                            .cell(row, "external_id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let title = tbl
                            .cell(row, "title")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let relation = tbl
                            .cell(row, "relation")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let yes_prob_pct = tbl.cell(row, "yes_prob_pct").and_then(Value::as_f64);
                        let delta_7d_pp = tbl.cell(row, "delta_7d_pp").and_then(Value::as_f64);
                        let link_basis = tbl
                            .cell(row, "link_basis")
                            .and_then(Value::as_str)
                            .unwrap_or("narrative_only")
                            .to_string();
                        let thin_or_context_only = tbl
                            .cell(row, "thin_or_context_only")
                            .and_then(Value::as_bool)
                            .unwrap_or(true);
                        let raw_url = tbl.cell(row, "url").and_then(Value::as_str);
                        let url = prediction_market_url(raw_venue, &contract_id, raw_url);
                        McpContractSummary {
                            venue: crate::cli_format::display_venue(raw_venue).to_string(),
                            contract_id,
                            title,
                            relation,
                            link_basis,
                            thin_or_context_only,
                            yes_prob_pct,
                            delta_7d_pp,
                            url,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        let ins_available = dossier.insiders.status != crate::stats::MetricStatus::Missing;
        McpPositioning {
            short_10d_avg_pct: dossier.short_volume.avg_10d_short_pct,
            short_90d_pctl: dossier.short_volume.percentile_90d,
            short_as_of: dossier.short_volume.as_of.clone(),
            ins_status: enum_snake(&dossier.insiders.status),
            ins_disc_buys_90d_usd: ins_available
                .then_some(dossier.insiders.discretionary_buys.total_usd),
            ins_disc_buys_30d_usd: dossier
                .insiders
                .discretionary_cluster_buy_30d
                .as_ref()
                .map(|c| c.total_usd),
            ins_disc_sells_90d_usd: ins_available.then_some(dossier.insiders.other_sells.total_usd),
            ins_10b5_1_sells_90d_usd: ins_available
                .then_some(dossier.insiders.plan_10b5_1_sells.total_usd),
            ins_ex_fin_sells_90d_usd: dossier.insiders.exercise_financed_sells_90d_usd,
            ins_net_90d_usd: ins_available.then(|| {
                round2(
                    dossier.insiders.discretionary_buys.total_usd
                        - dossier.insiders.other_sells.total_usd,
                )
            }),
            ins_regime: ins_available.then(|| enum_snake(&dossier.insiders.signal_regime)),
            ins_latest_accession: dossier.insiders.latest_accession_no.clone(),
            ins_latest_edgar_url: dossier.insiders.latest_edgar_url.clone(),
            ins_notable: pick_notable_insiders(txs, cik.as_deref(), 3),
            pm_status: enum_snake(&dossier.prediction_markets.status),
            pm_max_delta_7d_pp: dossier.prediction_markets.max_abs_delta_7d_pp,
            pm_contracts,
        }
    });

    let apewisdom_status = match dossier.attention.retail_chatter.status {
        crate::stats::MetricStatus::Missing => "unavailable",
        _ if dossier.attention.retail_chatter.rank.is_some() => "ranked",
        _ => "not_in_top_200",
    }
    .to_string();
    let attention = want_att.then(|| McpAttention {
        wiki_status: enum_snake(&dossier.attention.wikipedia.status),
        wiki_90d_pctl: dossier.attention.wikipedia.percentile_90d,
        wiki_7d_vs_90d_x: dossier.attention.wikipedia.ratio_7d_to_90d_median,
        news_status: enum_snake(&dossier.attention.news_velocity.status),
        news_vel_90d_pctl: dossier.attention.news_velocity.percentile_90d,
        news_3d_count: dossier.attention.news_velocity.unique_clusters_3d,
        apewisdom_status,
        apewisdom_rank: dossier.attention.retail_chatter.rank,
        apewisdom_mentions_24h: dossier.attention.retail_chatter.mentions_24h,
        retail_chatter_status: (dossier.attention.retail_chatter.status
            == crate::stats::MetricStatus::Thin)
            .then(|| "thin".to_string()),
    });

    let filing_diffs_preview = if want_for || want_diff {
        f_ctx
            .filing_text_diffs
            .iter()
            .filter(|d| d.is_material)
            .take(2)
            .map(|d| McpFilingDiffPreview {
                form: d.form.clone(),
                item_code: d.item_code.clone(),
                filing_date: d.filing_date.clone(),
                accession_no: d.accession_no.clone(),
                jaccard_churn: d.jaccard_churn,
                risk_keywords: d.risk_keywords.clone(),
                edgar_url: d.edgar_url.clone(),
            })
            .collect()
    } else {
        Vec::new()
    };

    let recent_filings = if want_val || want_for {
        dossier
            .market_context
            .recent_filings
            .items
            .as_ref()
            .map(|tbl| {
                tbl.rows
                    .iter()
                    .take(4)
                    .map(|row| McpRecentFiling {
                        date: tbl
                            .cell(row, "date")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        summary: tbl
                            .cell(row, "summary")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        edgar_url: tbl
                            .cell(row, "url")
                            .and_then(Value::as_str)
                            .map(String::from),
                    })
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let changes_since_last_scan = if want_diff {
        dossier
            .changes_since_last_scan
            .map(|d| McpSnapshotDiffCompact {
                baseline_date: d.previous_snapshot_date,
                current_date: d.current_snapshot_date,
                severity: enum_snake(&d.severity),
                added_flags: d.added_flags,
                removed_flags: d.removed_flags,
                top_moves: d
                    .material_metric_moves
                    .into_iter()
                    .take(5)
                    .map(|m| {
                        json!({
                            "metric": m.metric,
                            "prev": m.previous_value,
                            "curr": m.current_value,
                            "delta": m.delta,
                        })
                    })
                    .collect(),
            })
    } else {
        None
    };

    let untrusted_text = if want_att {
        let mut ut = dossier.untrusted_text;
        ut.headlines.rows.truncate(5);
        (!ut.headlines.rows.is_empty()).then_some(ut)
    } else {
        None
    };

    let enhancers_inactive: Vec<String> = dossier
        .data_completeness
        .optional_enhancers_inactive
        .iter()
        .filter_map(|s| {
            let key = s.split([' ', '(']).next().unwrap_or("").trim();
            (!key.is_empty()).then(|| key.to_string())
        })
        .collect();

    let valuation_state = dossier
        .divergence_context
        .contrarian_regime
        .as_ref()
        .map(|r| r.valuation_state)
        .unwrap_or_else(|| {
            classify_valuation_with_forensics(
                Some(val),
                Some(&dossier.fundamental_context.forensics),
                &RegimeThresholds::DEFAULT,
            )
        });
    let crowd_state = dossier
        .divergence_context
        .contrarian_regime
        .as_ref()
        .map(|r| r.crowd_state)
        .unwrap_or_else(|| {
            let as_of_date = dossier.as_of_utc.get(..10);
            let crowd_degraded = dossier.degraded_sources.iter().any(|d| {
                d.known_source()
                    .is_some_and(crate::service::UpstreamSource::is_retail_attention_telemetry)
            });
            classify_crowd(
                &EmpiricalFlagInputs {
                    wiki: Some(&dossier.attention.wikipedia),
                    news_velocity: Some(&dossier.attention.news_velocity),
                    retail_chatter: Some(&dossier.attention.retail_chatter),
                    as_of: as_of_date,
                    crowd_telemetry_degraded: crowd_degraded,
                    ..Default::default()
                },
                &RegimeThresholds::DEFAULT,
            )
        });
    let has_cheap_anchor = has_cheap_valuation_anchor(val, &RegimeThresholds::DEFAULT);
    let regime_enum = dossier
        .divergence_context
        .contrarian_regime
        .as_ref()
        .and_then(|r| r.regime);
    let is_compounder = is_cash_generative_compounder(Some(&f_ctx.forensics));

    let allowed_verdicts = resolve_allowed_verdicts(
        f_ctx.forensic_summary.forensic_gate_active,
        valuation_state,
        crowd_state,
        regime_enum,
        has_cheap_anchor,
        is_compounder,
    );
    let falsification_anchors = build_dossier_falsification_anchors(
        f_ctx.forensic_summary.forensic_gate_active,
        valuation_state,
        regime_enum,
        dossier.insiders.status != crate::stats::MetricStatus::Missing,
        dossier.insiders.signal_regime,
        f_ctx
            .forensics
            .sbc_fcf
            .as_value()
            .map(|s| s.sbc_adjusted_fcf_ttm_usd),
        f_ctx.capital.refinancing.as_value().map(|r| r.tier),
    );

    let mut payload = McpTickerDossier {
        symbol: dossier.symbol,
        name: dossier.name,
        cik,
        issuer_class: issuer_class.as_str().to_string(),
        archetype_tags: f_ctx.forensic_summary.archetype_tags.clone(),
        as_of_utc: dossier.as_of_utc,
        cache_age_hours,
        is_stale,
        last_synced_accession,
        last_synced_edgar_url,
        triage_bucket: enum_snake(&dossier.triage_bucket),
        confidence_cap: dossier.data_completeness.confidence_cap,
        cap_reasons: dossier.data_completeness.cap_reasons,
        enhancers_inactive,
        empirical_flags: dossier.empirical_flags,
        contrarian_regime: regime_enum.map(|reg| enum_snake(&reg)),
        valuation_state: Some(valuation_state.as_str().to_string()),
        crowd_state: Some(crowd_state.as_str().to_string()),
        not_applicable,
        quarantined_metrics,
        allowed_verdicts,
        mandatory_disclosures: Vec::new(),
        falsification_anchors,
        valuation,
        forensics,
        positioning,
        attention,
        filing_diffs_preview,
        recent_filings,
        changes_since_last_scan,
        degraded_sources: dossier.degraded_sources,
        truncated: false,
        truncated_fields: Vec::new(),
        untrusted_text,
    };
    sync_dossier_disclosures(&mut payload);
    payload
}

pub(super) fn sync_dossier_disclosures(payload: &mut McpTickerDossier) {
    let mut items = common_disclosures_prefix(
        &payload.confidence_cap,
        payload.is_stale,
        payload.cache_age_hours,
        &payload.cap_reasons,
    );
    if !payload.degraded_sources.is_empty() {
        let names: Vec<&str> = payload
            .degraded_sources
            .iter()
            .map(|d| d.source_name.as_str())
            .collect();
        items.push(format!("degraded_sources={}", names.join(",")));
    }
    if !payload.enhancers_inactive.is_empty() {
        items.push(format!(
            "enhancers_inactive={}",
            payload.enhancers_inactive.join(",")
        ));
    }
    if !payload.not_applicable.is_empty() {
        let keys: Vec<&str> = payload
            .not_applicable
            .iter()
            .filter_map(|s| s.split(':').next().map(str::trim))
            .filter(|s| !s.is_empty())
            .collect();
        if !keys.is_empty() {
            items.push(format!("not_applicable={}", keys.join(",")));
        }
    }
    if !payload.quarantined_metrics.is_empty() {
        let keys: Vec<&str> = payload
            .quarantined_metrics
            .iter()
            .filter_map(|s| s.split(':').next().map(str::trim))
            .filter(|s| !s.is_empty())
            .collect();
        if !keys.is_empty() {
            items.push(format!("quarantined_metrics={}", keys.join(",")));
        }
    }
    push_truncated_disclosure(&mut items, payload.truncated, &payload.truncated_fields);
    if let Some(url) = payload.last_synced_edgar_url.as_deref().or_else(|| {
        payload
            .forensics
            .as_ref()
            .and_then(|f| f.xbrl_edgar_url.as_deref())
    }) {
        items.push(format!("edgar={url}"));
    }
    payload.mandatory_disclosures = items;
}

impl McpTickerDossier {
    fn trim_field(&mut self, field: &str, pop: impl Fn(&mut Self) -> bool) -> bool {
        while !fits_budget(self, MAX_SUMMARY_PAYLOAD_BYTES) && pop(self) {
            mark_truncated(&mut self.truncated, &mut self.truncated_fields, field);
        }
        fits_budget(self, MAX_SUMMARY_PAYLOAD_BYTES)
    }
}

fn trim_dossier_once(payload: &mut McpTickerDossier) {
    if fits_budget(payload, MAX_SUMMARY_PAYLOAD_BYTES) {
        return;
    }
    if payload.trim_field("recent_filings", |p| p.recent_filings.pop().is_some()) {
        return;
    }
    let _ = payload.trim_field("untrusted_text.headlines", |p| {
        p.untrusted_text
            .as_mut()
            .and_then(|ut| ut.headlines.rows.pop())
            .is_some()
    });
    if payload
        .untrusted_text
        .as_ref()
        .is_some_and(|ut| ut.headlines.rows.is_empty())
    {
        payload.untrusted_text = None;
    }
    if fits_budget(payload, MAX_SUMMARY_PAYLOAD_BYTES) {
        return;
    }
    if payload.trim_field("filing_diffs_preview", |p| {
        p.filing_diffs_preview.pop().is_some()
    }) {
        return;
    }
    if payload.trim_field("changes_since_last_scan.top_moves", |p| {
        p.changes_since_last_scan
            .as_mut()
            .and_then(|c| c.top_moves.pop())
            .is_some()
    }) {
        return;
    }
    if payload.changes_since_last_scan.is_some() && !fits_budget(payload, MAX_SUMMARY_PAYLOAD_BYTES)
    {
        payload.changes_since_last_scan = None;
        mark_truncated(
            &mut payload.truncated,
            &mut payload.truncated_fields,
            "changes_since_last_scan",
        );
    }
    if fits_budget(payload, MAX_SUMMARY_PAYLOAD_BYTES) {
        return;
    }
    if payload.trim_field("positioning.ins_notable", |p| {
        p.positioning
            .as_mut()
            .and_then(|pos| pos.ins_notable.pop())
            .is_some()
    }) {
        return;
    }
    if payload.trim_field("positioning.pm_contracts", |p| {
        p.positioning
            .as_mut()
            .and_then(|pos| pos.pm_contracts.pop())
            .is_some()
    }) {
        return;
    }
    let _ = payload.trim_field("forensics.acute_events_90d", |p| {
        p.forensics
            .as_mut()
            .and_then(|f| f.acute_events_90d.pop())
            .is_some()
    });
}

pub(super) fn enforce_dossier_budget(payload: &mut McpTickerDossier) {
    for _ in 0..3 {
        trim_dossier_once(payload);
        sync_dossier_disclosures(payload);
        if fits_budget(payload, MAX_SUMMARY_PAYLOAD_BYTES) {
            break;
        }
    }
}

fn round1(v: f64) -> f64 {
    crate::stats::round1(v)
}
