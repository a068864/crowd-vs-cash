use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::{DateTime, Days, Duration, NaiveDate, Utc};
use serde_json::json;

use crate::config::{ALL_NEWS_SOURCES, RSS_NEWS_SOURCES};
use crate::db::cache::cache_has_key_conn;
use crate::db::repo::{
    AnalystRecommendationRecord, CompanyValuationRecord, DailyMetricRow, EpsEstimateSnapshotRecord,
    EquityDailyPriceRecord, EventLinkRecord, FilingTextDiffRecord, InsiderSyncMetaRecord,
    InsiderTxRecord, MarketQuoteRecord, PredictionSnapshotRecord, RetailChatterRecord,
    SecAcuteEventRecord, SecXbrlQuarterRecord, TextEvidenceRecord, TickerRecord,
    TickerSnapshotRecord, WikiSpikeAuditRecord, edgar_filing_index_url,
    get_all_latest_two_snapshots_conn, get_analyst_recommendations_conn,
    get_company_valuation_conn, get_daily_metrics_conn, get_earnings_records_conn,
    get_eps_estimate_snapshots_conn, get_equity_daily_prices_conn, get_insider_sync_meta_conn,
    get_insider_transactions_conn, get_issuer_class_conn,
    get_latest_eps_estimate_target_period_conn, get_latest_snapshot_conn,
    get_macro_series_observations_conn, get_market_quote_conn,
    get_prediction_snapshots_for_links_conn, get_previous_snapshot_conn,
    get_retail_chatter_daily_conn, get_retail_chatter_sync_dates_conn, get_sec_xbrl_quarters_conn,
    get_snapshot_on_or_before_conn, get_ticker_conn, get_wiki_spike_audit_conn,
    list_all_active_market_titles_conn, list_degraded_sources_conn,
    list_degraded_sources_for_all_symbols_conn, list_event_links_conn, list_filing_text_diffs_conn,
    list_sec_acute_events_conn, list_watched_tickers_conn, query_text_evidence_conn,
    upsert_snapshot_conn,
};
use crate::error::{CvcError, Result, SourceErrorRecord};
use crate::sources::{clean_snippet, headline_matches_ticker};
use crate::stats::{
    AcuteSecEventSummary, AnalystRatingStats, CapitalInput, CapitalStats, CompactTable,
    ConfidenceCap, ContrarianRegimeAssessment, DataReadiness, EarningsStats, EmpiricalFlag,
    EmpiricalFlagInputs, EpsRevisionStats, ExpectationsStats, FilingDiffGateInput, FinraShortStats,
    ForensicsInput, ForensicsStats, InsiderStats, IssuerClass, LinkedMarketStats, MarketQuoteStats,
    MetricStatus, MetricValue, NewsVelocityStats, PeriodicFilingRef, PredictionMarketsStats,
    RecentFilingsStats, RegimeThresholds, RetailChatterStats, STORY_CLUSTER_CONTAINMENT_THRESHOLD,
    STORY_CLUSTER_JACCARD_THRESHOLD, STORY_CLUSTER_MIN_TOKENS, STORY_CLUSTER_WINDOW_SECS,
    SecFundamentalsStats, SnapshotDiff, SnapshotDiffReport, SnapshotDiffStatus, SuppressedMetric,
    TriageBucket, ValuationStats, WikiStats, apply_insider_sync_meta, apply_wiki_spike_filter,
    classify_contrarian_regime, classify_nt_filing_state, compute_analyst_rating_stats,
    compute_capital, compute_earnings_stats_with_alignment,
    compute_eps_revision_stats_with_alignment, compute_expectations_with_cagr_outcome,
    compute_finra_short_stats, compute_forensics, compute_insider_stats,
    compute_news_velocity_stats, compute_prediction_markets_stats, compute_quote_stats,
    compute_retail_chatter_stats, compute_sec_fundamentals_stats,
    compute_valuation_stats_with_history, compute_wiki_stats, detect_financial_co_movement,
    diff_snapshots, evaluate_empirical_flags_with_regime, evaluate_forensic_gate,
    extract_publisher_name, fiscal_period_label, format_diff_baseline,
    is_restatement_disclosure_keyword, is_retailer_leases, round1, round2,
    sbc_adjusted_fcf_cagr_5y_detailed, sbc_adjusted_fcf_provenance, ttm_sbc_adjusted_fcf_usd,
    ttm_xbrl_sum,
};

use super::markets::build_cached_link_stats_from_snaps;
use super::{
    AttentionDimension, CvcService, DegradedSource, DimensionCaveat, DimensionDegradation,
    DossierCompleteness, EquityDivergenceContext, FilingTextDiffSummary, ForensicSummary,
    FundamentalContext, MarketContext, NarrativeDimension, SnapshotMetrics, TICKER_DOSSIER_SCHEMA,
    TickerCacheFreshness, TickerDossier, TickerSnapshot, UNTRUSTED_TEXT_BOUNDARY,
    UntrustedTextBlock, WatchlistCacheFreshness, WatchlistScanRow, normalize_symbol,
};

struct CachedTickerBundle {
    state: ComputedTickerState,
    ttm_ebit_usd: Option<f64>,
    raw_headlines: Vec<TextEvidenceRecord>,
    txs: Vec<InsiderTxRecord>,
    degraded_sources: Vec<DegradedSource>,
}

struct FundamentalContextInputs<'a> {
    rates: (Option<f64>, Option<f64>, Option<f64>),
    acute_events: &'a [SecAcuteEventRecord],
    as_of_date: Option<&'a str>,
    periodic_filings: &'a [PeriodicFilingRef],
    has_restatement_disclosure: bool,
}

fn collect_periodic_filing_refs(
    q_rows: &[SecXbrlQuarterRecord],
    diffs: &[FilingTextDiffSummary],
    raw_filings: Option<&[TextEvidenceRecord]>,
) -> Vec<PeriodicFilingRef> {
    let mut out: Vec<PeriodicFilingRef> = Vec::new();
    let mut push_ref = |form: &str, filing_date: &str| {
        if filing_date.trim().is_empty() {
            return;
        }
        let f = form.trim();
        let d = filing_date.trim();
        if !out.iter().any(|p| p.form == f && p.filing_date == d) {
            out.push(PeriodicFilingRef {
                form: f.to_string(),
                filing_date: d.to_string(),
            });
        }
    };
    for r in q_rows {
        if let Some(filed) = &r.filed_date {
            let form = if r.fiscal_period == "FY" {
                "10-K"
            } else {
                "10-Q"
            };
            push_ref(form, filed);
        }
    }
    for d in diffs {
        let up = d.form.trim().to_ascii_uppercase();
        if matches!(up.as_str(), "10-Q" | "10-Q/A" | "10-K" | "10-K/A") {
            push_ref(&up, &d.filing_date);
        }
    }
    if let Some(raw) = raw_filings {
        for r in raw {
            let Some(dt) = DateTime::from_timestamp(r.published_at, 0) else {
                continue;
            };
            let date_str = dt.format("%Y-%m-%d").to_string();
            let up = r.title_or_text.trim_start().to_ascii_uppercase();
            if up.starts_with("NT ") {
                continue;
            }
            let body = up.strip_prefix("FORM ").unwrap_or(&up);
            let form = if body.starts_with("10-Q/A") {
                Some("10-Q/A")
            } else if body.starts_with("10-Q") {
                Some("10-Q")
            } else if body.starts_with("10-K/A") {
                Some("10-K/A")
            } else if body.starts_with("10-K") {
                Some("10-K")
            } else {
                None
            };
            if let Some(f) = form {
                push_ref(f, &date_str);
            }
        }
    }
    out
}

fn diffs_have_restatement_disclosure(diffs: &[FilingTextDiffSummary]) -> bool {
    diffs.iter().filter(|d| d.is_material).any(|d| {
        d.risk_keywords.as_deref().is_some_and(|raw| {
            raw.split([',', ';']).map(str::trim).any(|kw| {
                if kw.is_empty() {
                    return false;
                }
                let kw_low = kw.to_ascii_lowercase();
                let proxy_clawback =
                    d.form == "DEF 14A" && d.item_code == "clawback" && kw_low == "restatement";
                !proxy_clawback && is_restatement_disclosure_keyword(&kw_low)
            })
        })
    })
}

/// Computes the three fundamental stat blocks shared by the dossier and the
/// standalone `get_fundamental_forensics` reader.
fn compute_fundamental_stats(
    market_cap_usd: Option<f64>,
    quote_rec: Option<&MarketQuoteRecord>,
    q_rows: &[SecXbrlQuarterRecord],
    issuer_class: IssuerClass,
    cik: Option<&str>,
    extra: FundamentalContextInputs<'_>,
) -> (ForensicsStats, MetricValue<ExpectationsStats>, CapitalStats) {
    let (hy_oas_pct, ig_oas_pct, benchmark_5y_treasury_pct) = extra.rates;
    let forensics = compute_forensics(ForensicsInput {
        rows: q_rows,
        issuer: issuer_class,
        cik,
        benchmark_5y_treasury_pct,
        ig_oas_pct,
        hy_oas_pct,
        acute_events: extra.acute_events,
        as_of_date: extra.as_of_date,
        periodic_filings: extra.periodic_filings,
        has_restatement_disclosure: extra.has_restatement_disclosure,
    });
    // Match equity valuation (market cap) to SBC-adjusted levered equity FCF (OCF - |CapEx| - SBC)
    // and equity hurdle rates (10%/12%).
    let expectations = compute_expectations_with_cagr_outcome(
        market_cap_usd,
        ttm_sbc_adjusted_fcf_usd(q_rows),
        sbc_adjusted_fcf_cagr_5y_detailed(q_rows),
        issuer_class,
        sbc_adjusted_fcf_provenance(q_rows, cik),
    );
    let capital = compute_capital(CapitalInput {
        quote: quote_rec,
        rows: q_rows,
        issuer: issuer_class,
        cik,
        hy_oas_pct,
        ig_oas_pct,
        market_cap_usd,
    });
    (forensics, expectations, capital)
}

fn push_if_not_applicable<T>(
    out: &mut Vec<SuppressedMetric>,
    metric: &str,
    value: &MetricValue<T>,
) {
    if let MetricValue::NotApplicable { reason } = value {
        out.push(SuppressedMetric {
            metric: metric.to_string(),
            reason: reason.clone(),
        });
    }
}

struct ForensicSummaryInput<'a> {
    issuer_class: IssuerClass,
    valuation: &'a ValuationStats,
    forensics: &'a ForensicsStats,
    expectations: &'a MetricValue<ExpectationsStats>,
    capital: &'a CapitalStats,
    xbrl_rows: &'a [SecXbrlQuarterRecord],
    acute_events: &'a [SecAcuteEventRecord],
    periodic_filings: &'a [PeriodicFilingRef],
    filing_text_diffs: &'a [FilingTextDiffSummary],
    as_of: Option<&'a str>,
}

fn filing_diff_gate_inputs(diffs: &[FilingTextDiffSummary]) -> Vec<FilingDiffGateInput<'_>> {
    diffs
        .iter()
        .map(|d| FilingDiffGateInput {
            form: d.form.as_str(),
            item_code: d.item_code.as_str(),
            is_material: d.is_material,
            jaccard_churn: d.jaccard_churn,
            risk_keywords: d.risk_keywords.as_deref(),
        })
        .collect()
}

fn compute_forensic_summary(input: ForensicSummaryInput<'_>) -> ForensicSummary {
    let ForensicSummaryInput {
        issuer_class,
        valuation,
        forensics,
        expectations,
        capital,
        xbrl_rows,
        acute_events,
        periodic_filings,
        filing_text_diffs,
        as_of,
    } = input;
    let mut archetype_tags = vec![issuer_class.as_str().to_string()];

    // Check latest balance sheet for material ASC 842 operating leases (retailer/lease-heavy).
    let latest_bs = xbrl_rows
        .iter()
        .max_by(|a, b| a.period_end.cmp(&b.period_end));
    let operating_lease_usd = latest_bs
        .and_then(|r| r.operating_lease_liability_usd)
        .filter(|v| v.is_finite() && *v > 0.0);
    let total_debt_usd = latest_bs
        .and_then(|r| r.total_debt_usd)
        .filter(|v| v.is_finite() && *v > 0.0);

    let operating_lease_pct_debt = match (operating_lease_usd, total_debt_usd) {
        (Some(lease), Some(debt)) => Some(round2((lease / debt) * 100.0)),
        _ => None,
    };
    let material_leases = latest_bs.is_some_and(is_retailer_leases);
    if material_leases {
        archetype_tags.push("retailer_leases".to_string());
    }

    let high_sbc = forensics
        .sbc_fcf
        .as_value()
        .is_some_and(|s| s.sbc_pct_revenue >= 15.0 || s.sbc_pct_ocf.is_some_and(|pct| pct >= 50.0));
    if high_sbc {
        archetype_tags.push("saas_high_sbc".to_string());
    }

    let mut suppressed_metrics = valuation.suppressed_multiples.clone();
    push_if_not_applicable(
        &mut suppressed_metrics,
        "forensics.sbc_fcf",
        &forensics.sbc_fcf,
    );
    push_if_not_applicable(
        &mut suppressed_metrics,
        "forensics.dilution",
        &forensics.dilution,
    );
    push_if_not_applicable(
        &mut suppressed_metrics,
        "forensics.sloan_accruals",
        &forensics.sloan_accruals,
    );
    push_if_not_applicable(
        &mut suppressed_metrics,
        "forensics.piotroski",
        &forensics.piotroski,
    );
    push_if_not_applicable(
        &mut suppressed_metrics,
        "forensics.beneish",
        &forensics.beneish,
    );
    push_if_not_applicable(
        &mut suppressed_metrics,
        "forensics.working_capital_divergence",
        &forensics.working_capital_divergence,
    );
    push_if_not_applicable(&mut suppressed_metrics, "forensics.roic", &forensics.roic);
    push_if_not_applicable(
        &mut suppressed_metrics,
        "forensics.refinancing_cliff",
        &forensics.refinancing_cliff,
    );
    push_if_not_applicable(&mut suppressed_metrics, "expectations", expectations);
    push_if_not_applicable(
        &mut suppressed_metrics,
        "capital.waterfall_ttm",
        &capital.waterfall_ttm,
    );
    push_if_not_applicable(
        &mut suppressed_metrics,
        "capital.buyback_efficiency",
        &capital.buyback_efficiency,
    );
    push_if_not_applicable(
        &mut suppressed_metrics,
        "capital.shareholder_yield",
        &capital.shareholder_yield,
    );
    push_if_not_applicable(
        &mut suppressed_metrics,
        "capital.refinancing",
        &capital.refinancing,
    );

    let latest_total_assets_usd = xbrl_rows
        .iter()
        .filter(|r| r.total_assets_usd.is_some_and(|v| v.is_finite() && v > 0.0))
        .max_by(|a, b| a.period_end.cmp(&b.period_end))
        .and_then(|r| r.total_assets_usd);
    let diff_gate_inputs = filing_diff_gate_inputs(filing_text_diffs);
    let gate = evaluate_forensic_gate(
        &EmpiricalFlagInputs {
            valuation: Some(valuation),
            forensics: Some(forensics),
            capital: Some(capital),
            acute_events: Some(acute_events),
            periodic_filings: Some(periodic_filings),
            filing_diffs: Some(&diff_gate_inputs),
            total_assets_usd: latest_total_assets_usd,
            as_of,
            ..Default::default()
        },
        &RegimeThresholds::DEFAULT,
    );

    for sm in gate.suppressed_metrics {
        if !suppressed_metrics.contains(&sm) {
            suppressed_metrics.push(sm);
        }
    }

    let kw_set: BTreeSet<String> = gate
        .severe_keywords
        .into_iter()
        .chain(gate.informational_keywords)
        .collect();
    let filing_diff_risk_keywords: Vec<String> = kw_set.into_iter().collect();

    let acute_distress_shocks_90d: Vec<String> = forensics
        .acute_sec_shocks_90d
        .iter()
        .map(|s| match &s.cure_annotation {
            Some(note) => format!("{} ({}; {note})", s.form, s.filing_date),
            None => format!("{} ({}): {}", s.form, s.filing_date, s.label),
        })
        .collect();

    ForensicSummary {
        archetype_tags,
        suppressed_metrics,
        forensic_triggers: gate.triggers,
        forensic_gate_active: gate.active,
        filing_diff_risk_keywords,
        max_filing_jaccard_churn: gate.max_filing_jaccard_churn,
        operating_lease_pct_debt,
        acute_distress_shocks_90d,
    }
}

fn metric_status_str(status: MetricStatus) -> &'static str {
    match status {
        MetricStatus::Ok => "ok",
        MetricStatus::Thin => "thin",
        MetricStatus::Missing => "missing",
        MetricStatus::Suspect => "suspect",
    }
}

fn compute_equity_divergence_context(
    empirical_flags: &[String],
    contrarian_regime: Option<ContrarianRegimeAssessment>,
) -> EquityDivergenceContext {
    let mut ctx = EquityDivergenceContext::default();
    for flag in empirical_flags {
        // Typed exhaustive match: a new EmpiricalFlag variant fails compilation here
        // instead of being silently dropped by a wildcard arm.
        let Ok(typed) = flag.parse::<EmpiricalFlag>() else {
            continue;
        };
        match typed {
            EmpiricalFlag::WikiAttentionSpike
            | EmpiricalFlag::NewsVolumeSpike
            | EmpiricalFlag::NewsNarrativeSpikeNoCatalyst
            | EmpiricalFlag::NewsVolumeSpikeCatalystUnavailable
            | EmpiricalFlag::RetailChatterSpike => ctx.crowd_attention_flags.push(flag.clone()),
            EmpiricalFlag::FinraShortTopDecile
            | EmpiricalFlag::FinraShortBottomDecile
            | EmpiricalFlag::InsiderClusterBuying
            | EmpiricalFlag::InsiderHeavySelling
            | EmpiricalFlag::InsiderExerciseFinancedSelling
            | EmpiricalFlag::Form144SupplyCluster
            | EmpiricalFlag::OddsSharpMove => ctx.positioning_flags.push(flag.clone()),
            EmpiricalFlag::AnalystCrowdedBuy
            | EmpiricalFlag::AnalystCrowdedSellOrHold
            | EmpiricalFlag::ValuationPeBottomQuintile5y
            | EmpiricalFlag::ValuationPeTopQuintile5y
            | EmpiricalFlag::ValuationPbBottomQuintile5y
            | EmpiricalFlag::ValuationPbTopQuintile5y
            | EmpiricalFlag::ValuationEvEbitdaBottomQuintile5y
            | EmpiricalFlag::ValuationEvEbitdaTopQuintile5y
            | EmpiricalFlag::ValuationDislocationPositiveRevisions
            | EmpiricalFlag::ValuationCheapFallingEstimates
            | EmpiricalFlag::ValuationRichFallingEstimates
            | EmpiricalFlag::ContrarianNeglect => ctx.valuation_consensus_flags.push(flag.clone()),
            EmpiricalFlag::SloanAccrualsHigh
            | EmpiricalFlag::SloanAccrualsElevated
            | EmpiricalFlag::BeneishMManipulationWindow
            | EmpiricalFlag::BeneishMGreyZone
            | EmpiricalFlag::PiotroskiWeak
            | EmpiricalFlag::HighSbcBurn
            | EmpiricalFlag::ChronicDilution
            | EmpiricalFlag::ArOutpacingRevenue
            | EmpiricalFlag::InventoryOutpacingRevenue
            | EmpiricalFlag::SecAcuteDistressShock
            | EmpiricalFlag::UnresolvedIcfrOrEnforcementShock
            | EmpiricalFlag::SecDebtObligationEvent
            | EmpiricalFlag::CrowdedContestedCompounder
            | EmpiricalFlag::ContestedCompounder
            | EmpiricalFlag::CrowdedValueTrap
            | EmpiricalFlag::ValueTrap
            | EmpiricalFlag::CrowdedRichDivergence
            | EmpiricalFlag::RichMultipleDivergence
            | EmpiricalFlag::FundamentalDeterioration
            | EmpiricalFlag::BuybackMirage
            | EmpiricalFlag::UncoveredPayout
            | EmpiricalFlag::RefinancingCliff => ctx.forensic_trap_flags.push(flag.clone()),
            EmpiricalFlag::CompoundingMoat => ctx.quality_moat_flags.push(flag.clone()),
        }
    }
    ctx.contrarian_regime = contrarian_regime.filter(|a| a.regime.is_some());
    ctx
}

/// Single triage predicate shared by the watchlist scan and the full dossier.
fn triage_bucket_for(
    empirical_flags: &[String],
    value_trap_gate_active: bool,
    filing_text_diffs: &[FilingTextDiffSummary],
) -> TriageBucket {
    if !empirical_flags.is_empty()
        || value_trap_gate_active
        || filing_text_diffs.iter().any(|d| {
            d.is_material
                && (d.has_risk_keywords
                    || d.is_high_churn
                    || d.modal_hardening_count > 0
                    || d.extraction_confidence == "truncated_head")
        })
    {
        TriageBucket::ActionReviewRequired
    } else {
        TriageBucket::QuietThesisIntact
    }
}

struct ConfidenceCapStatuses {
    valuation: MetricStatus,
    sec_fundamentals: MetricStatus,
    insiders: MetricStatus,
    short_volume: MetricStatus,
    quote: MetricStatus,
    analyst_ratings: MetricStatus,
    news_velocity: MetricStatus,
    wiki: MetricStatus,
}

fn compute_confidence_cap_with_reasons(
    statuses: &ConfidenceCapStatuses,
    errors: &[SourceErrorRecord],
    degraded_sources: &[DegradedSource],
    finnhub_configured: bool,
) -> (ConfidenceCap, Vec<String>) {
    let extra_degraded: Vec<&DegradedSource> = degraded_sources
        .iter()
        .filter(|d| {
            !errors
                .iter()
                .any(|e| e.source.split(':').next().unwrap_or(&e.source) == d.source_name)
        })
        .collect();
    let total_faults = errors.len() + extra_degraded.len();

    let mut cap_reasons = Vec::new();
    let mut low = false;
    if matches!(
        statuses.valuation,
        MetricStatus::Missing | MetricStatus::Suspect
    ) {
        low = true;
        cap_reasons.push(format!(
            "valuation is {}",
            metric_status_str(statuses.valuation)
        ));
    }
    if statuses.sec_fundamentals == MetricStatus::Missing {
        low = true;
        cap_reasons.push("sec_fundamentals is missing".to_string());
    }
    if statuses.insiders == MetricStatus::Missing && statuses.short_volume == MetricStatus::Missing
    {
        low = true;
        cap_reasons
            .push("both insiders and short_volume positioning feeds are missing".to_string());
    }
    if total_faults >= 3 {
        low = true;
        if errors.is_empty() {
            let names = extra_degraded
                .iter()
                .map(|d| format!("{}:{}", d.source_name, d.failure_kind.as_str()))
                .collect::<Vec<_>>()
                .join(", ");
            cap_reasons.push(format!(
                "{} persisted degraded sources ({names})",
                extra_degraded.len()
            ));
        } else if extra_degraded.is_empty() {
            cap_reasons.push(format!("{} upstream source errors", errors.len()));
        } else {
            cap_reasons.push(format!(
                "{} upstream source errors + {} persisted degraded sources",
                errors.len(),
                extra_degraded.len()
            ));
        }
    }

    let mut moderate = false;
    if !low {
        for (dim, status) in [
            ("valuation", statuses.valuation),
            ("quote", statuses.quote),
            ("analyst_ratings", statuses.analyst_ratings),
            ("insiders", statuses.insiders),
            ("short_volume", statuses.short_volume),
            ("news_velocity", statuses.news_velocity),
            ("wikipedia", statuses.wiki),
        ] {
            if status != MetricStatus::Ok {
                moderate = true;
                cap_reasons.push(format!("{dim} is {}", metric_status_str(status)));
            }
        }
        if !errors.is_empty() {
            moderate = true;
            cap_reasons.push(format!("{} upstream source error(s)", errors.len()));
        }
        if !extra_degraded.is_empty() {
            moderate = true;
            let names = extra_degraded
                .iter()
                .map(|d| format!("{}:{}", d.source_name, d.failure_kind.as_str()))
                .collect::<Vec<_>>()
                .join(", ");
            cap_reasons.push(format!(
                "{} degraded source(s) ({names})",
                extra_degraded.len()
            ));
        }
        if !finnhub_configured {
            moderate = true;
            cap_reasons.push("FINNHUB_API_KEY not configured".to_string());
        }
    }

    let cap = if low {
        ConfidenceCap::Low
    } else if moderate {
        ConfidenceCap::Moderate
    } else {
        ConfidenceCap::High
    };
    (cap, cap_reasons)
}

fn compute_dossier_completeness(
    st: &ComputedTickerState,
    narrative: &NarrativeDimension,
    errors: &[SourceErrorRecord],
    degraded_sources: &[DegradedSource],
    finnhub_configured: bool,
    fred_configured: bool,
) -> DossierCompleteness {
    let mut ok_dimensions = Vec::new();
    let mut degraded_dimensions = Vec::new();
    let mut ok_with_caveats = Vec::new();

    let entries = [
        (
            "quote",
            st.quote.status,
            st.quote.reason.as_deref(),
            st.quote.as_of.as_deref(),
            None,
        ),
        (
            "valuation",
            st.valuation.status,
            st.valuation.reason.as_deref(),
            st.valuation.as_of.as_deref(),
            st.valuation.confidence_flag.as_deref(),
        ),
        (
            "analyst_ratings",
            st.analyst_ratings.status,
            st.analyst_ratings.reason.as_deref(),
            st.analyst_ratings.as_of.as_deref(),
            None,
        ),
        (
            "eps_revisions",
            st.eps_revisions.status,
            st.eps_revisions.reason.as_deref(),
            st.eps_revisions.as_of.as_deref(),
            None,
        ),
        (
            "earnings",
            st.earnings.status,
            st.earnings.reason.as_deref(),
            st.earnings.as_of.as_deref(),
            None,
        ),
        (
            "sec_fundamentals",
            st.sec_fundamentals.status,
            st.sec_fundamentals.reason.as_deref(),
            st.sec_fundamentals.as_of.as_deref(),
            None,
        ),
        (
            "recent_filings",
            st.recent_filings.status,
            st.recent_filings.reason.as_deref(),
            st.recent_filings.as_of.as_deref(),
            None,
        ),
        (
            "wikipedia",
            st.wiki.status,
            st.wiki.reason.as_deref(),
            st.wiki.as_of.as_deref(),
            None,
        ),
        (
            "news_velocity",
            st.news_velocity.status,
            st.news_velocity.reason.as_deref(),
            st.news_velocity.as_of.as_deref(),
            st.news_velocity.confidence_flag.as_deref(),
        ),
        (
            "retail_chatter",
            st.retail_chatter.status,
            st.retail_chatter.reason.as_deref(),
            st.retail_chatter.as_of.as_deref(),
            None,
        ),
        (
            "narrative",
            narrative.status,
            narrative.reason.as_deref(),
            narrative.as_of.as_deref(),
            None,
        ),
        (
            "insiders",
            st.insiders.status,
            st.insiders.reason.as_deref(),
            st.insiders.as_of.as_deref(),
            st.insiders.confidence_flag.as_deref(),
        ),
        (
            "short_volume",
            st.short_volume.status,
            st.short_volume.reason.as_deref(),
            st.short_volume.as_of.as_deref(),
            None,
        ),
        (
            "prediction_markets",
            st.prediction_markets.status,
            st.prediction_markets.reason.as_deref(),
            st.prediction_markets.as_of.as_deref(),
            None,
        ),
    ];

    for (dim, status, reason, as_of, conf_flag) in entries {
        if status == MetricStatus::Ok {
            ok_dimensions.push(dim.to_string());
            let notable_flag = conf_flag.filter(|f| *f != "high" && *f != "issuer_cik_verified");
            if reason.is_some() || notable_flag.is_some() {
                ok_with_caveats.push(DimensionCaveat {
                    dimension: dim.to_string(),
                    confidence_flag: notable_flag.map(str::to_string),
                    reason: reason.map(str::to_string),
                });
            }
        } else {
            degraded_dimensions.push(DimensionDegradation {
                dimension: dim.to_string(),
                status: metric_status_str(status).to_string(),
                reason: reason.map(str::to_string),
                as_of: as_of.map(str::to_string),
            });
        }
    }

    let mut optional_enhancers_inactive = Vec::new();
    if !finnhub_configured {
        optional_enhancers_inactive.push(
            "finnhub (FINNHUB_API_KEY not set: quotes, 5y valuation multiples, analyst ratings, and earnings unavailable)"
                .to_string(),
        );
    }
    if !fred_configured {
        optional_enhancers_inactive.push(
            "fred (FRED_API_KEY not set: credit spreads for refinancing stress unavailable)"
                .to_string(),
        );
    }

    let (cap, cap_reasons) = compute_confidence_cap_with_reasons(
        &ConfidenceCapStatuses {
            valuation: st.valuation.status,
            sec_fundamentals: st.sec_fundamentals.status,
            insiders: st.insiders.status,
            short_volume: st.short_volume.status,
            quote: st.quote.status,
            analyst_ratings: st.analyst_ratings.status,
            news_velocity: st.news_velocity.status,
            wiki: st.wiki.status,
        },
        errors,
        degraded_sources,
        finnhub_configured,
    );
    let confidence_cap = cap.as_str().to_string();

    let mut missing_count = 0usize;
    let mut thin_count = 0usize;
    let mut suspect_count = 0usize;
    for (_, status, _, _, _) in entries {
        match status {
            MetricStatus::Missing => missing_count += 1,
            MetricStatus::Thin => thin_count += 1,
            MetricStatus::Suspect => suspect_count += 1,
            MetricStatus::Ok => {}
        }
    }
    let identity_unresolved = st.wiki.status == MetricStatus::Suspect
        && st.sec_fundamentals.status == MetricStatus::Missing;
    let readiness = if missing_count == 0
        && thin_count == 0
        && suspect_count == 0
        && errors.is_empty()
        && degraded_sources.is_empty()
    {
        DataReadiness::Ready
    } else {
        DataReadiness::Partial
    };

    DossierCompleteness {
        confidence_cap,
        cap_reasons,
        ok_dimensions,
        degraded_dimensions,
        ok_with_caveats,
        optional_enhancers_inactive,
        source_error_count: errors.len(),
        identity_unresolved,
        readiness,
        missing_count,
        thin_count,
        suspect_count,
    }
}

impl CvcService {
    pub async fn analyze_ticker(
        &self,
        raw_symbol: &str,
        force_refresh: bool,
    ) -> Result<TickerDossier> {
        if force_refresh {
            self.prune_stale_rows().await;
        }

        let symbol = normalize_symbol(raw_symbol)?;
        let mut ticker = match self.db.get_ticker(&symbol).await? {
            Some(t) if t.cik.is_some() && t.wiki_slug.is_some() => t,
            Some(_) | None => self.ensure_cached_ticker(&symbol).await?,
        };

        let mut errors: Vec<SourceErrorRecord> = Vec::new();
        self.sync_ticker_sources(&mut ticker, force_refresh, &mut errors)
            .await;

        self.build_ticker_dossier_with_links(&ticker, true, force_refresh, errors)
            .await
    }

    pub async fn get_ticker_diff(
        &self,
        raw_symbol: &str,
        since: Option<&str>,
    ) -> Result<SnapshotDiffReport> {
        let symbol = normalize_symbol(raw_symbol)?;
        let (since, baseline) = parse_snapshot_since(since)?;
        let sym_q = symbol.clone();
        let (current_record, previous_record, diff_rows) = self
            .db
            .with_conn(move |conn| {
                let (curr, prev) = load_ticker_diff_records_conn(conn, &sym_q, baseline)?;
                let diff_rows = list_filing_text_diffs_conn(conn, &sym_q, 16)?;
                Ok((curr, prev, diff_rows))
            })
            .await?;
        let mut report =
            build_snapshot_diff_report(symbol, since, current_record, previous_record)?;
        report.filing_text_highlights = select_filing_text_highlights(diff_rows);
        Ok(report)
    }

    /// Read-only fundamental forensics reader (DB only, no network): XBRL accounting
    /// forensics, reverse-DCF expectations, capital deployment, and filing text diffs.
    pub async fn get_fundamental_forensics(&self, raw_symbol: &str) -> Result<FundamentalContext> {
        let symbol = normalize_symbol(raw_symbol)?;
        let today = Utc::now().date_naive();
        let today_str = today.format("%Y-%m-%d").to_string();
        let spread_since = (today - Duration::days(21)).format("%Y-%m-%d").to_string();
        let acute_since = (today - Duration::days(90)).format("%Y-%m-%d").to_string();
        let sym_q = symbol.clone();
        let loaded = self
            .db
            .with_conn(move |conn| {
                let Some(ticker) = get_ticker_conn(conn, &sym_q)? else {
                    return Ok(None);
                };
                let q_rows = get_sec_xbrl_quarters_conn(conn, &ticker.symbol, 64)?;
                let daily_prices = get_equity_daily_prices_conn(conn, &ticker.symbol, 1900)?;
                let quote_rec = get_market_quote_conn(conn, &ticker.symbol)?;
                let val_cache = get_company_valuation_conn(conn, &ticker.symbol)?;
                let issuer_class = get_issuer_class_conn(conn, &ticker.symbol)?
                    .and_then(|label| IssuerClass::from_label(&label))
                    .unwrap_or_default();
                let (hy_oas_pct, ig_oas_pct, benchmark_5y_treasury_pct) =
                    latest_refinancing_rates_conn(conn, &spread_since)?;
                let diff_rows = list_filing_text_diffs_conn(conn, &ticker.symbol, 16)?;
                let acute_events =
                    list_sec_acute_events_conn(conn, &ticker.symbol, &acute_since, 200)?;
                Ok(Some((
                    ticker,
                    q_rows,
                    daily_prices,
                    quote_rec,
                    val_cache,
                    issuer_class,
                    hy_oas_pct,
                    ig_oas_pct,
                    benchmark_5y_treasury_pct,
                    diff_rows,
                    acute_events,
                )))
            })
            .await?;

        let (
            ticker,
            q_rows,
            daily_prices,
            quote_rec,
            val_cache,
            issuer_class,
            hy_oas_pct,
            ig_oas_pct,
            benchmark_5y_treasury_pct,
            diff_rows,
            acute_events,
        ) = loaded.ok_or_else(|| {
            CvcError::InvalidArg(format!(
                "unknown ticker '{symbol}'; add it to the watchlist first"
            ))
        })?;

        let valuation = compute_valuation_stats_with_history(
            quote_rec.as_ref(),
            val_cache.as_ref(),
            &q_rows,
            issuer_class,
            &[],
            &daily_prices,
        );
        let filing_text_diffs =
            build_filing_text_diff_summaries(diff_rows, ticker.cik.as_deref(), &q_rows);
        let periodic_filings = collect_periodic_filing_refs(&q_rows, &filing_text_diffs, None);
        let has_restatement_disclosure = diffs_have_restatement_disclosure(&filing_text_diffs);
        let (forensics, expectations, capital) = compute_fundamental_stats(
            valuation.market_cap_usd,
            quote_rec.as_ref(),
            &q_rows,
            issuer_class,
            ticker.cik.as_deref(),
            FundamentalContextInputs {
                rates: (hy_oas_pct, ig_oas_pct, benchmark_5y_treasury_pct),
                acute_events: &acute_events,
                as_of_date: Some(&today_str),
                periodic_filings: &periodic_filings,
                has_restatement_disclosure,
            },
        );
        let forensic_summary = compute_forensic_summary(ForensicSummaryInput {
            issuer_class,
            valuation: &valuation,
            forensics: &forensics,
            expectations: &expectations,
            capital: &capital,
            xbrl_rows: &q_rows,
            acute_events: &acute_events,
            periodic_filings: &periodic_filings,
            filing_text_diffs: &filing_text_diffs,
            as_of: Some(&today_str),
        });
        Ok(FundamentalContext {
            issuer_class,
            forensics,
            expectations,
            capital,
            filing_text_diffs,
            forensic_summary,
        })
    }

    pub async fn get_watchlist_diff(&self, since: Option<&str>) -> Result<Vec<SnapshotDiffReport>> {
        let (since_label, baseline) = parse_snapshot_since(since)?;
        let pairs = self
            .db
            .with_conn(move |conn| {
                let tickers = list_watched_tickers_conn(conn)?;
                let mut out = Vec::with_capacity(tickers.len());
                if matches!(baseline, SnapshotSince::Last) {
                    let mut map = get_all_latest_two_snapshots_conn(conn)?;
                    for t in tickers {
                        if t.symbol.starts_with("__") {
                            continue;
                        }
                        let (curr, prev) = match map.remove(&t.symbol) {
                            Some((c, p)) => (Some(c), p),
                            None => (None, None),
                        };
                        let diff_rows = list_filing_text_diffs_conn(conn, &t.symbol, 16)?;
                        out.push((t.symbol, curr, prev, diff_rows));
                    }
                } else {
                    for t in tickers {
                        if t.symbol.starts_with("__") {
                            continue;
                        }
                        let (curr, prev) =
                            load_ticker_diff_records_conn(conn, &t.symbol, baseline)?;
                        let diff_rows = list_filing_text_diffs_conn(conn, &t.symbol, 16)?;
                        out.push((t.symbol, curr, prev, diff_rows));
                    }
                }
                Ok(out)
            })
            .await?;

        let mut reports = Vec::with_capacity(pairs.len());
        for (symbol, current_record, previous_record, diff_rows) in pairs {
            let mut report = build_snapshot_diff_report(
                symbol,
                since_label.clone(),
                current_record,
                previous_record,
            )?;
            report.filing_text_highlights = select_filing_text_highlights(diff_rows);
            reports.push(report);
        }
        Ok(reports)
    }

    /// Linked prediction-market titles keyed by the snapshot metric key
    /// (`venue:external_id`) so diff views can show full contract questions.
    pub async fn get_market_titles(&self, raw_symbol: &str) -> Result<BTreeMap<String, String>> {
        let symbol = normalize_symbol(raw_symbol)?;
        let links = self.db.list_event_links(&symbol).await?;
        Ok(links
            .into_iter()
            .filter(|link| !link.title.trim().is_empty())
            .map(|link| (format!("{}:{}", link.venue, link.external_id), link.title))
            .collect())
    }

    /// Loads all active linked prediction-market titles across the watchlist in one query.
    pub async fn get_watchlist_market_titles(&self) -> Result<BTreeMap<String, String>> {
        let grouped = self
            .db
            .with_conn(|c| list_all_active_market_titles_conn(c))
            .await?;
        let mut flat = BTreeMap::new();
        for per_sym in grouped.into_values() {
            flat.extend(per_sym);
        }
        Ok(flat)
    }

    pub async fn scan_watchlist(
        &self,
        sort_by: &str,
        limit: usize,
    ) -> Result<Vec<WatchlistScanRow>> {
        let now = Utc::now();
        let now_ts = now.timestamp();
        let today = now.date_naive();
        let today_str = today.format("%Y-%m-%d").to_string();
        let since_date = (now - Duration::days(95)).format("%Y-%m-%d").to_string();
        let insider_since_date = (now - Duration::days(90)).format("%Y-%m-%d").to_string();
        let since_90d_ts = now_ts - 90 * 86_400;
        let spread_since = (today - Duration::days(21)).format("%Y-%m-%d").to_string();
        let news_sources = ALL_NEWS_SOURCES;
        let rss_sources = RSS_NEWS_SOURCES;
        let earnings_as_of = earnings_reference_date(now);

        let loaded = self
            .db
            .with_conn(move |conn| {
                let tickers: Vec<TickerRecord> = list_watched_tickers_conn(conn)?
                    .into_iter()
                    .filter(|t| !t.symbol.starts_with("__"))
                    .collect();
                let shared = load_shared_ticker_state_conn(conn, &since_date, &spread_since)?;
                let degraded_all = list_degraded_sources_for_all_symbols_conn(conn)?;
                let mut per_ticker = Vec::with_capacity(tickers.len());
                for t in tickers {
                    let inputs = load_ticker_inputs_conn(
                        conn,
                        &t,
                        &since_date,
                        &insider_since_date,
                        since_90d_ts,
                        news_sources,
                        rss_sources,
                        true,
                        false,
                        Some(&earnings_as_of),
                    )?;
                    per_ticker.push((t, inputs));
                }
                Ok((shared, degraded_all, per_ticker))
            })
            .await?;

        let (shared, degraded_all, per_ticker) = loaded;
        let mut market_degraded: Vec<DegradedSource> = Vec::new();
        let mut by_symbol_degraded: BTreeMap<String, Vec<DegradedSource>> = BTreeMap::new();
        for (scope, item) in degraded_all {
            if scope == "__MARKET__" {
                market_degraded.push(item);
            } else {
                by_symbol_degraded.entry(scope).or_default().push(item);
            }
        }
        let mut rows = Vec::with_capacity(per_ticker.len());
        for (t, inputs) in per_ticker {
            let linked_market_rows = inputs
                .links
                .iter()
                .filter_map(|link| {
                    let snaps = inputs.link_snaps.get(&link.id)?;
                    build_cached_link_stats_from_snaps(link, snaps, now_ts)
                })
                .collect();
            let mut degraded_sources: Vec<DegradedSource> =
                by_symbol_degraded.remove(&t.symbol).unwrap_or_default();
            for m in &market_degraded {
                if !degraded_sources
                    .iter()
                    .any(|d| d.source_name == m.source_name)
                {
                    degraded_sources.push(m.clone());
                }
            }
            degraded_sources.sort_by(|a, b| a.source_name.cmp(&b.source_name));
            let (st, _) = assemble_ticker_state(
                &t,
                inputs,
                &shared,
                linked_market_rows,
                now_ts,
                &today_str,
                &degraded_sources,
                &[],
                self.config.finnhub_api_key.is_some(),
            );
            let insider_data_available = st.insiders.status != MetricStatus::Missing;

            let pe_valuation_band = st.valuation.pe_5y_band;
            let analyst_crowding = st.analyst_ratings.crowding;
            let wiki_percentile_band = st.wiki.percentile_band;
            let news_vel_percentile_band = st.news_velocity.percentile_band;
            let finra_short_percentile_band = st.short_volume.percentile_band;
            let insider_regime = st.insiders.signal_regime;
            let acute_shock_count_90d = st.forensics.acute_sec_shocks_90d.len();
            let triage_bucket = triage_bucket_for(
                &st.empirical_flags,
                st.forensic_summary.forensic_gate_active,
                &st.filing_text_diffs,
            );
            rows.push(WatchlistScanRow {
                symbol: t.symbol,
                name: t.name,
                flag_count: st.empirical_flags.len(),
                empirical_flags: st.empirical_flags,
                wiki_status: st.wiki.status,
                wiki_90d_pctl: st.wiki.percentile_90d,
                wiki_7d_vs_90d_ratio: st.wiki.ratio_7d_to_90d_median,
                finra_short_90d_pctl: st.short_volume.percentile_90d,
                finra_short_10d_avg_pct: st.short_volume.avg_10d_short_pct,
                insider_discretionary_buys_usd_90d: insider_data_available
                    .then_some(st.insiders.discretionary_buys.total_usd),
                insider_other_sells_usd_90d: insider_data_available
                    .then_some(st.insiders.other_sells.total_usd),
                insider_10b5_1_sells_usd_90d: insider_data_available
                    .then_some(st.insiders.plan_10b5_1_sells.total_usd),
                analyst_buy_pct: st.analyst_ratings.buy_pct,
                analyst_count: st.analyst_ratings.total_analysts,
                news_vel_90d_pctl: st.news_velocity.percentile_90d,
                retail_chatter_rank: st.retail_chatter.rank,
                pe_ttm: st.valuation.pe_ttm,
                fcf_yield_pct: st.valuation.fcf_yield_pct,
                max_odds_delta_7d_pp: st.prediction_markets.max_abs_delta_7d_pp,
                pe_valuation_band,
                analyst_crowding,
                wiki_percentile_band,
                news_vel_percentile_band,
                finra_short_percentile_band,
                insider_regime,
                triage_bucket,
                acute_shock_count_90d,
                contrarian_regime: st.contrarian_regime.regime,
                degraded_sources,
            });
        }

        match sort_by.trim().to_lowercase().as_str() {
            "wiki_pct_desc" => sort_rows_by_f64(&mut rows, |r| r.wiki_90d_pctl, true),
            "short_pct_desc" => sort_rows_by_f64(&mut rows, |r| r.finra_short_90d_pctl, true),
            "insider_buys_desc" => {
                sort_rows_by_f64(&mut rows, |r| r.insider_discretionary_buys_usd_90d, true);
            }
            "odds_move_desc" => sort_rows_by_f64(&mut rows, |r| r.max_odds_delta_7d_pp, true),
            "analyst_buy_desc" => sort_rows_by_f64(&mut rows, |r| r.analyst_buy_pct, true),
            "analyst_buy_asc" => sort_rows_by_f64(&mut rows, |r| r.analyst_buy_pct, false),
            "news_vel_desc" => sort_rows_by_f64(&mut rows, |r| r.news_vel_90d_pctl, true),
            "pe_asc" => sort_rows_by_f64(&mut rows, |r| r.pe_ttm, false),
            "fcf_yield_desc" => sort_rows_by_f64(&mut rows, |r| r.fcf_yield_pct, true),
            "flag_count" => rows.sort_by(|a, b| {
                b.flag_count
                    .cmp(&a.flag_count)
                    .then_with(|| a.symbol.cmp(&b.symbol))
            }),
            other => {
                return Err(CvcError::InvalidArg(format!(
                    "unsupported sort_by '{other}'; expected flag_count, wiki_pct_desc, news_vel_desc, short_pct_desc, insider_buys_desc, odds_move_desc, analyst_buy_desc, analyst_buy_asc, pe_asc, or fcf_yield_desc"
                )));
            }
        }

        rows.truncate(limit.clamp(1, 100));
        Ok(rows)
    }

    async fn compute_cached_ticker_state(
        &self,
        ticker: &TickerRecord,
        refresh_links: bool,
        force_refresh_links: bool,
        include_dossier_extras: bool,
        errors: &mut Vec<SourceErrorRecord>,
        shared: Option<&SharedTickerState>,
    ) -> Result<CachedTickerBundle> {
        let now = Utc::now();
        let now_ts = now.timestamp();
        let today = now.date_naive();
        let today_str = today.format("%Y-%m-%d").to_string();
        let since_date = (now - Duration::days(95)).format("%Y-%m-%d").to_string();
        let insider_since_date = (now - Duration::days(90)).format("%Y-%m-%d").to_string();
        let since_90d_ts = now_ts - 90 * 86_400;
        let spread_since = (today - Duration::days(21)).format("%Y-%m-%d").to_string();
        let earnings_as_of = earnings_reference_date(now);
        let ticker_clone = ticker.clone();
        let owned_shared;
        let (mut inputs, degraded_sources, shared_ref) = if let Some(s) = shared {
            let (inputs, degraded) = self
                .db
                .with_conn(move |conn| {
                    load_ticker_inputs_and_degraded_conn(
                        conn,
                        &ticker_clone,
                        &since_date,
                        &insider_since_date,
                        since_90d_ts,
                        include_dossier_extras,
                        Some(&earnings_as_of),
                    )
                })
                .await?;
            (inputs, degraded, s)
        } else {
            let (inputs, loaded_shared, degraded) = self
                .db
                .with_conn(move |conn| {
                    let (inputs, degraded) = load_ticker_inputs_and_degraded_conn(
                        conn,
                        &ticker_clone,
                        &since_date,
                        &insider_since_date,
                        since_90d_ts,
                        include_dossier_extras,
                        Some(&earnings_as_of),
                    )?;
                    let loaded_shared =
                        load_shared_ticker_state_conn(conn, &since_date, &spread_since)?;
                    Ok((inputs, loaded_shared, degraded))
                })
                .await?;
            owned_shared = loaded_shared;
            (inputs, degraded, &owned_shared)
        };

        let linked_market_rows = if refresh_links {
            self.refresh_links_parallel(
                &inputs.links,
                force_refresh_links,
                &inputs.link_snaps,
                now_ts,
                errors,
            )
            .await
        } else {
            inputs
                .links
                .iter()
                .filter_map(|link| {
                    let snaps = inputs.link_snaps.get(&link.id)?;
                    build_cached_link_stats_from_snaps(link, snaps, now_ts)
                })
                .collect()
        };

        let raw_headlines = std::mem::take(&mut inputs.raw_headlines);
        let ttm_ebit_usd = ttm_xbrl_sum(&inputs.q_rows, |r| r.operating_income_usd).map(|(v, _)| v);
        let (state, mut txs) = assemble_ticker_state(
            ticker,
            inputs,
            shared_ref,
            linked_market_rows,
            now_ts,
            &today_str,
            &degraded_sources,
            errors,
            self.config.finnhub_api_key.is_some(),
        );
        if !include_dossier_extras {
            txs.clear();
        }
        Ok(CachedTickerBundle {
            state,
            ttm_ebit_usd,
            raw_headlines,
            txs,
            degraded_sources,
        })
    }

    async fn capture_ticker_snapshot(
        &self,
        ticker: &TickerRecord,
        state: &ComputedTickerState,
        captured_at: &str,
    ) -> Result<Option<SnapshotDiff>> {
        let snapshot_date = captured_at.get(..10).unwrap_or(captured_at).to_string();
        let (current, record) = TickerSnapshot::new_with_record(
            ticker.symbol.clone(),
            snapshot_date.clone(),
            captured_at.to_string(),
            state.empirical_flags.iter().cloned().collect(),
            build_snapshot_metrics(state),
        );
        let symbol = ticker.symbol.clone();
        let previous = self
            .db
            .with_conn(move |conn| {
                let prev = get_previous_snapshot_conn(conn, &symbol, &snapshot_date)?;
                upsert_snapshot_conn(conn, &record)?;
                Ok(prev)
            })
            .await?
            .map(TickerSnapshot::from_record)
            .transpose()?;
        Ok(previous
            .as_ref()
            .map(|previous| diff_snapshots(previous, &current)))
    }

    pub(super) async fn load_shared_ticker_state(&self) -> Result<SharedTickerState> {
        let now = Utc::now();
        let since_date = (now - Duration::days(95)).format("%Y-%m-%d").to_string();
        let spread_since = (now.date_naive() - Duration::days(21))
            .format("%Y-%m-%d")
            .to_string();
        self.db
            .with_conn(move |conn| load_shared_ticker_state_conn(conn, &since_date, &spread_since))
            .await
    }

    pub(super) async fn capture_synced_ticker_snapshot(
        &self,
        ticker: &TickerRecord,
        force_refresh_links: bool,
        errors: &mut Vec<SourceErrorRecord>,
        shared: Option<&SharedTickerState>,
    ) -> Result<()> {
        let as_of_utc = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let bundle = self
            .compute_cached_ticker_state(ticker, true, force_refresh_links, false, errors, shared)
            .await?;
        self.capture_ticker_snapshot(ticker, &bundle.state, &as_of_utc)
            .await?;
        Ok(())
    }

    pub async fn build_ticker_dossier(
        &self,
        ticker: &TickerRecord,
        force_refresh: bool,
        errors: Vec<SourceErrorRecord>,
    ) -> Result<TickerDossier> {
        self.build_ticker_dossier_with_links(ticker, force_refresh, force_refresh, errors)
            .await
    }

    async fn build_ticker_dossier_with_links(
        &self,
        ticker: &TickerRecord,
        refresh_links: bool,
        force_refresh_links: bool,
        mut errors: Vec<SourceErrorRecord>,
    ) -> Result<TickerDossier> {
        let as_of_utc = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let bundle = self
            .compute_cached_ticker_state(
                ticker,
                refresh_links,
                force_refresh_links,
                true,
                &mut errors,
                None,
            )
            .await?;
        let changes_since_last_scan = self
            .capture_ticker_snapshot(ticker, &bundle.state, &as_of_utc)
            .await?;
        Ok(self.assemble_dossier_from_state(
            ticker,
            as_of_utc,
            bundle,
            changes_since_last_scan,
            errors,
        ))
    }

    fn assemble_dossier_from_state(
        &self,
        ticker: &TickerRecord,
        as_of_utc: String,
        bundle: CachedTickerBundle,
        changes_since_last_scan: Option<SnapshotDiff>,
        errors: Vec<SourceErrorRecord>,
    ) -> TickerDossier {
        let CachedTickerBundle {
            mut state,
            raw_headlines: raw_headlines_all,
            degraded_sources,
            ..
        } = bundle;
        // Dimension 2 (metadata) + Untrusted Text block (placed last)
        let raw_headlines: Vec<TextEvidenceRecord> = raw_headlines_all
            .into_iter()
            .filter(|r| {
                headline_matches_ticker(&r.title_or_text, &ticker.symbol, Some(&ticker.name))
            })
            .collect();

        let (headlines_table, headlines_deduped, latest_text_date, all_sources) =
            build_untrusted_text_table_with_company(raw_headlines, "H", 12, Some(&ticker.name));

        let total_kept = headlines_table.rows.len();
        let (nar_status, nar_reason) = if total_kept >= 3 {
            (MetricStatus::Ok, None)
        } else if total_kept > 0 {
            (
                MetricStatus::Thin,
                Some(format!("only {total_kept} headlines cached")),
            )
        } else {
            (
                MetricStatus::Missing,
                Some("no headlines cached".to_string()),
            )
        };

        let narrative = NarrativeDimension {
            status: nar_status,
            reason: nar_reason,
            as_of: latest_text_date,
            headlines_count: headlines_table.rows.len(),
            headlines_deduped,
            sources: all_sources.into_iter().collect(),
        };

        let untrusted_text = UntrustedTextBlock {
            trust_boundary: UNTRUSTED_TEXT_BOUNDARY.to_string(),
            headlines: headlines_table,
        };

        let data_completeness = compute_dossier_completeness(
            &state,
            &narrative,
            &errors,
            &degraded_sources,
            self.config.finnhub_api_key.is_some(),
            self.config.fred_api_key.is_some(),
        );
        let divergence_context = compute_equity_divergence_context(
            &state.empirical_flags,
            Some(state.contrarian_regime.clone()),
        );
        let filing_text_diffs = std::mem::take(&mut state.filing_text_diffs);
        let forensic_summary = std::mem::take(&mut state.forensic_summary);
        let triage_bucket = triage_bucket_for(
            &state.empirical_flags,
            forensic_summary.forensic_gate_active,
            &filing_text_diffs,
        );
        let fundamental_context = FundamentalContext {
            issuer_class: state.issuer_class,
            forensics: state.forensics,
            expectations: state.expectations,
            capital: state.capital,
            filing_text_diffs,
            forensic_summary,
        };

        TickerDossier {
            schema: TICKER_DOSSIER_SCHEMA.to_string(),
            symbol: ticker.symbol.clone(),
            name: ticker.name.clone(),
            cik: ticker.cik.clone(),
            as_of_utc,
            empirical_flags: state.empirical_flags,
            data_completeness,
            divergence_context,
            changes_since_last_scan,
            attention: AttentionDimension {
                wikipedia: state.wiki,
                news_velocity: state.news_velocity,
                retail_chatter: state.retail_chatter,
            },
            narrative,
            insiders: state.insiders,
            short_volume: state.short_volume,
            prediction_markets: state.prediction_markets,
            market_context: MarketContext {
                quote: state.quote,
                valuation: state.valuation,
                analyst_ratings: state.analyst_ratings,
                eps_revisions: state.eps_revisions,
                earnings: state.earnings,
                sec_fundamentals: state.sec_fundamentals,
                recent_filings: state.recent_filings,
            },
            fundamental_context,
            source_errors: errors,
            degraded_sources,
            triage_bucket,
            untrusted_text,
        }
    }

    /// Read-only freshness inspection for a single ticker's local SQLite cache.
    pub async fn ticker_cache_freshness(&self, raw_symbol: &str) -> Result<TickerCacheFreshness> {
        let symbol = normalize_symbol(raw_symbol)?;
        let now_ts = Utc::now().timestamp();
        let max_mkt = self.config.max_market_cache_age_hours;
        let max_sec = self.config.max_sec_cache_age_hours;
        let sym_q = symbol.clone();
        let (exists, market_ts, sec_ts, last_synced_accession) = self
            .db
            .with_conn(move |conn| {
                let exists = get_ticker_conn(conn, &sym_q)?.is_some();
                if !exists {
                    return Ok((false, None, None, None));
                }
                let (m_ts, s_ts, acc) = ticker_cache_timestamps_conn(conn, &sym_q)?;
                Ok((true, m_ts, s_ts, acc))
            })
            .await?;

        if !exists {
            return Ok(TickerCacheFreshness {
                exists: false,
                market_age_hours: None,
                sec_age_hours: None,
                cache_age_hours: None,
                last_synced_accession: None,
                is_stale: true,
            });
        }

        let (market_age_hours, sec_age_hours, cache_age_hours, is_stale) =
            evaluate_ticker_freshness(market_ts, sec_ts, now_ts, max_mkt, max_sec);

        Ok(TickerCacheFreshness {
            exists: true,
            market_age_hours,
            sec_age_hours,
            cache_age_hours,
            last_synced_accession,
            is_stale,
        })
    }

    /// Read-only freshness inspection across all tracked watchlist tickers.
    pub async fn watchlist_cache_freshness(&self) -> Result<WatchlistCacheFreshness> {
        let now_ts = Utc::now().timestamp();
        let max_mkt = self.config.max_market_cache_age_hours;
        let max_sec = self.config.max_sec_cache_age_hours;
        let per_ticker = self
            .db
            .with_conn(|conn| watchlist_cache_timestamps_conn(conn))
            .await?;

        let tracked_count = per_ticker.len();
        if tracked_count == 0 {
            return Ok(WatchlistCacheFreshness {
                tracked_count: 0,
                freshest_age_hours: None,
                stalest_age_hours: None,
                is_stale: true,
            });
        }

        let mut freshest_age_hours: Option<f64> = None;
        let mut stalest_age_hours: Option<f64> = None;
        let mut any_stale = false;
        for (m_ts, s_ts) in per_ticker {
            let (_, _, eff_age, ticker_stale) =
                evaluate_ticker_freshness(m_ts, s_ts, now_ts, max_mkt, max_sec);
            any_stale |= ticker_stale;
            if let Some(age) = eff_age {
                freshest_age_hours = Some(freshest_age_hours.map_or(age, |prev| prev.min(age)));
                stalest_age_hours = Some(stalest_age_hours.map_or(age, |prev| prev.max(age)));
            }
        }

        Ok(WatchlistCacheFreshness {
            tracked_count,
            freshest_age_hours,
            stalest_age_hours,
            is_stale: any_stale,
        })
    }

    /// Strictly offline, read-only dossier assembly from SQLite (zero network or DB writes).
    pub async fn read_cached_ticker_dossier(
        &self,
        raw_symbol: &str,
    ) -> Result<Option<(TickerDossier, Vec<InsiderTxRecord>, Option<f64>)>> {
        let symbol = normalize_symbol(raw_symbol)?;
        let now = Utc::now();
        let as_of_utc = now.format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let sym_q = symbol.clone();
        let loaded = self
            .db
            .with_conn(move |conn| {
                let Some(ticker) = get_ticker_conn(conn, &sym_q)? else {
                    return Ok(None);
                };
                let curr_snap = get_latest_snapshot_conn(conn, &ticker.symbol)?;
                let prev_snap = match curr_snap.as_ref() {
                    Some(curr) => {
                        get_previous_snapshot_conn(conn, &ticker.symbol, &curr.snapshot_date)?
                    }
                    None => None,
                };
                Ok(Some((ticker, curr_snap, prev_snap)))
            })
            .await?;

        let Some((ticker, curr_snap, prev_snap)) = loaded else {
            return Ok(None);
        };

        let changes_since_last_scan = match (curr_snap, prev_snap) {
            (Some(curr_rec), Some(prev_rec)) => {
                let curr = TickerSnapshot::from_record(curr_rec)?;
                let prev = TickerSnapshot::from_record(prev_rec)?;
                Some(diff_snapshots(&prev, &curr))
            }
            _ => None,
        };

        let mut errors = Vec::new();
        let mut bundle = self
            .compute_cached_ticker_state(&ticker, false, false, true, &mut errors, None)
            .await?;

        let ttm_ebit_usd = bundle.ttm_ebit_usd;
        let txs = std::mem::take(&mut bundle.txs);
        let dossier = self.assemble_dossier_from_state(
            &ticker,
            as_of_utc,
            bundle,
            changes_since_last_scan,
            errors,
        );
        Ok(Some((dossier, txs, ttm_ebit_usd)))
    }

    /// Strictly offline, read-only SEC filing diff & 90d acute event reader with optional filter.
    pub async fn read_cached_filing_diffs(
        &self,
        raw_symbol: &str,
        section: Option<&str>,
        limit: usize,
    ) -> Result<
        Option<(
            TickerRecord,
            Vec<FilingTextDiffSummary>,
            Vec<AcuteSecEventSummary>,
            usize,
        )>,
    > {
        let symbol = normalize_symbol(raw_symbol)?;
        let today = Utc::now().date_naive();
        let acute_window_start = today - Duration::days(90);
        let acute_window_end = today + Duration::days(crate::stats::MAX_FUTURE_SKEW_DAYS);
        let acute_since = acute_window_start.format("%Y-%m-%d").to_string();
        let sym_q = symbol.clone();
        let loaded = self
            .db
            .with_conn(move |conn| {
                let Some(ticker) = get_ticker_conn(conn, &sym_q)? else {
                    return Ok(None);
                };
                let diff_rows = list_filing_text_diffs_conn(conn, &ticker.symbol, 64)?;
                let q_rows = get_sec_xbrl_quarters_conn(conn, &ticker.symbol, 64)?;
                let raw_filings =
                    query_text_evidence_conn(conn, &ticker.symbol, &["sec_filing"], None, 16)?;
                let acute_events =
                    list_sec_acute_events_conn(conn, &ticker.symbol, &acute_since, 100)?;
                Ok(Some((ticker, diff_rows, q_rows, raw_filings, acute_events)))
            })
            .await?;

        let Some((ticker, diff_rows, q_rows, raw_filings, acute_events)) = loaded else {
            return Ok(None);
        };

        let filter_norm = section
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);

        let all_diffs = build_filing_text_diff_summaries(diff_rows, ticker.cik.as_deref(), &q_rows);
        let periodic_refs = collect_periodic_filing_refs(&q_rows, &all_diffs, Some(&raw_filings));
        let has_restatement_diff = diffs_have_restatement_disclosure(&all_diffs);
        let has_402_90d = acute_events.iter().any(|e| {
            NaiveDate::parse_from_str(e.filing_date.trim(), "%Y-%m-%d")
                .is_ok_and(|d| d >= acute_window_start && d <= acute_window_end)
                && e.event_kind == crate::db::repo::SecAcuteEventKind::Item402NonRelianceRestatement
        });
        let has_restatement = has_402_90d || has_restatement_diff;

        let mut diffs: Vec<FilingTextDiffSummary> = all_diffs
            .into_iter()
            .filter(|d| d.is_material)
            .filter(|d| {
                let Some(ref f) = filter_norm else {
                    return true;
                };
                d.item_code.eq_ignore_ascii_case(f)
                    || d.form.eq_ignore_ascii_case(f)
                    || d.item_code.to_ascii_lowercase().contains(f)
            })
            .collect();

        let total_matching = diffs.len();
        diffs.truncate(limit.clamp(1, 20));

        let mut acute_summaries: Vec<AcuteSecEventSummary> = acute_events
            .into_iter()
            .filter(|e| {
                NaiveDate::parse_from_str(e.filing_date.trim(), "%Y-%m-%d")
                    .is_ok_and(|d| d >= acute_window_start && d <= acute_window_end)
            })
            .map(|e| {
                let (nt_filing_state, is_distress_shock, cure_annotation) = if matches!(
                    e.event_kind,
                    crate::db::repo::SecAcuteEventKind::LateFilingNt10q
                        | crate::db::repo::SecAcuteEventKind::LateFilingNt10k
                ) {
                    let state = classify_nt_filing_state(
                        e.event_kind,
                        &e.filing_date,
                        &periodic_refs,
                        has_restatement,
                    );
                    let shock = state.is_delinquent_active();
                    let note = state.annotation(&e.form);
                    (state, shock, note)
                } else {
                    (
                        crate::stats::NtFilingState::None,
                        e.event_kind.is_distress_shock(),
                        None,
                    )
                };
                AcuteSecEventSummary {
                    event_kind: e.event_kind,
                    form: e.form,
                    item_code: e.item_code,
                    filing_date: e.filing_date,
                    accession_no: e.accession_no.clone(),
                    edgar_url: edgar_filing_index_url(ticker.cik.as_deref(), &e.accession_no),
                    is_distress_shock,
                    label: e.event_kind.human_label().to_string(),
                    nt_filing_state,
                    cure_annotation,
                }
            })
            .collect();
        acute_summaries.sort_by(|a, b| {
            b.filing_date
                .cmp(&a.filing_date)
                .then_with(|| b.is_distress_shock.cmp(&a.is_distress_shock))
                .then_with(|| a.accession_no.cmp(&b.accession_no))
        });

        Ok(Some((ticker, diffs, acute_summaries, total_matching)))
    }
}

/// UTC-5 (US Eastern standard) reference date for earnings calendar filtering so
/// same-day US `amc` releases stay visible past 00:00 UTC.
fn earnings_reference_date(now: DateTime<Utc>) -> String {
    (now - Duration::hours(5)).format("%Y-%m-%d").to_string()
}

fn age_hours_from_ts(now_ts: i64, ts: i64) -> f64 {
    let secs = (now_ts - ts).max(0) as f64;
    round1(secs / 3600.0)
}

fn evaluate_ticker_freshness(
    market_ts: Option<i64>,
    sec_ts: Option<i64>,
    now_ts: i64,
    max_mkt: f64,
    max_sec: f64,
) -> (Option<f64>, Option<f64>, Option<f64>, bool) {
    let market_age = market_ts.map(|ts| age_hours_from_ts(now_ts, ts));
    let sec_age = sec_ts.map(|ts| age_hours_from_ts(now_ts, ts));
    let market_stale = market_age.is_some_and(|h| max_mkt <= 0.0 || h > max_mkt);
    let sec_stale = sec_age.is_some_and(|h| max_sec <= 0.0 || h > max_sec);
    let is_stale = (market_age.is_none() && sec_age.is_none()) || market_stale || sec_stale;
    let effective_age = if is_stale {
        [
            market_stale.then_some(market_age).flatten(),
            sec_stale.then_some(sec_age).flatten(),
        ]
        .into_iter()
        .flatten()
        .max_by(f64::total_cmp)
    } else {
        [market_age, sec_age]
            .into_iter()
            .flatten()
            .min_by(f64::total_cmp)
    };
    (market_age, sec_age, effective_age, is_stale)
}

fn watchlist_cache_timestamps_conn(
    conn: &rusqlite::Connection,
) -> rusqlite::Result<Vec<(Option<i64>, Option<i64>)>> {
    let tickers = list_watched_tickers_conn(conn)?
        .into_iter()
        .filter(|t| !t.symbol.starts_with("__"))
        .collect::<Vec<_>>();
    if tickers.is_empty() {
        return Ok(Vec::new());
    }

    let mut market_map: HashMap<String, i64> = HashMap::new();
    let record_max_i64 = |sql: &str, target: &mut HashMap<String, i64>| -> rusqlite::Result<()> {
        let mut stmt = conn.prepare_cached(sql)?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (sym, ts) = row?;
            target
                .entry(sym)
                .and_modify(|prev| *prev = (*prev).max(ts))
                .or_insert(ts);
        }
        Ok(())
    };

    for sql in [
        "SELECT symbol, MAX(updated_at) FROM daily_metrics GROUP BY symbol",
        "SELECT symbol, MAX(updated_at) FROM market_quotes GROUP BY symbol",
        "SELECT symbol, MAX(updated_at) FROM company_valuation_cache GROUP BY symbol",
        "SELECT symbol, MAX(updated_at) FROM analyst_recommendations GROUP BY symbol",
        "SELECT symbol, MAX(updated_at) FROM earnings_records GROUP BY symbol",
        "SELECT symbol, MAX(updated_at) FROM retail_chatter_daily GROUP BY symbol",
        "SELECT l.symbol, MAX(ps.captured_at) FROM prediction_snapshots ps \
         JOIN ticker_event_links l ON ps.link_id = l.id \
         WHERE l.active = 1 GROUP BY l.symbol",
    ] {
        record_max_i64(sql, &mut market_map)?;
    }

    {
        let mut stmt = conn.prepare_cached(
            "SELECT symbol, MAX(captured_at) FROM ticker_snapshots GROUP BY symbol",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })?;
        for row in rows {
            let (sym, captured_opt) = row?;
            if let Some(ts) = captured_opt
                .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
                .map(|dt| dt.timestamp())
            {
                market_map
                    .entry(sym)
                    .and_modify(|prev| *prev = (*prev).max(ts))
                    .or_insert(ts);
            }
        }
    }

    let mut sec_map: HashMap<String, i64> = HashMap::new();
    for sql in [
        "SELECT symbol, MAX(updated_at) FROM sec_xbrl_quarters GROUP BY symbol",
        "SELECT symbol, MAX(updated_at) FROM insider_sync_meta GROUP BY symbol",
        "SELECT symbol, MAX(updated_at) FROM edgar_filing_text_diffs GROUP BY symbol",
        "SELECT symbol, MAX(updated_at) FROM sec_acute_events GROUP BY symbol",
    ] {
        record_max_i64(sql, &mut sec_map)?;
    }

    Ok(tickers
        .into_iter()
        .map(|t| {
            (
                market_map.get(&t.symbol).copied(),
                sec_map.get(&t.symbol).copied(),
            )
        })
        .collect())
}

fn ticker_cache_timestamps_conn(
    conn: &rusqlite::Connection,
    sym: &str,
) -> rusqlite::Result<(Option<i64>, Option<i64>, Option<String>)> {
    use rusqlite::{OptionalExtension, params};

    let max_i64 = |sql: &str| -> rusqlite::Result<Option<i64>> {
        conn.prepare_cached(sql)?
            .query_row(params![sym], |r| r.get::<_, Option<i64>>(0))
    };

    let snap_ts: Option<i64> = conn
        .prepare_cached(
            "SELECT captured_at FROM ticker_snapshots WHERE symbol = ?1 ORDER BY snapshot_date DESC LIMIT 1",
        )?
        .query_row(params![sym], |r| r.get::<_, String>(0))
        .optional()?
        .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
        .map(|dt| dt.timestamp());

    let market_ts = [
        max_i64("SELECT MAX(updated_at) FROM daily_metrics WHERE symbol = ?1")?,
        max_i64("SELECT MAX(updated_at) FROM market_quotes WHERE symbol = ?1")?,
        max_i64("SELECT MAX(updated_at) FROM company_valuation_cache WHERE symbol = ?1")?,
        max_i64("SELECT MAX(updated_at) FROM analyst_recommendations WHERE symbol = ?1")?,
        max_i64("SELECT MAX(updated_at) FROM earnings_records WHERE symbol = ?1")?,
        max_i64("SELECT MAX(updated_at) FROM retail_chatter_daily WHERE symbol = ?1")?,
        max_i64(
            "SELECT MAX(ps.captured_at) FROM prediction_snapshots ps \
             JOIN ticker_event_links l ON ps.link_id = l.id \
             WHERE l.symbol = ?1 AND l.active = 1",
        )?,
        snap_ts,
    ]
    .into_iter()
    .flatten()
    .max();

    let sec_ts = [
        max_i64("SELECT MAX(updated_at) FROM sec_xbrl_quarters WHERE symbol = ?1")?,
        max_i64("SELECT MAX(updated_at) FROM insider_sync_meta WHERE symbol = ?1")?,
        max_i64("SELECT MAX(updated_at) FROM edgar_filing_text_diffs WHERE symbol = ?1")?,
        max_i64("SELECT MAX(updated_at) FROM sec_acute_events WHERE symbol = ?1")?,
    ]
    .into_iter()
    .flatten()
    .max();

    let acc_candidates = [
        conn.prepare_cached(
            "SELECT accession_no, COALESCE(filed_date, period_end), updated_at \
             FROM sec_xbrl_quarters \
             WHERE symbol = ?1 AND accession_no IS NOT NULL AND accession_no != '' \
             ORDER BY COALESCE(filed_date, period_end) DESC, updated_at DESC LIMIT 1",
        )?
        .query_row(params![sym], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .optional()?,
        conn.prepare_cached(
            "SELECT accession_no, filing_date, updated_at \
             FROM edgar_filing_text_diffs \
             WHERE symbol = ?1 AND accession_no != '' \
             ORDER BY filing_date DESC, updated_at DESC LIMIT 1",
        )?
        .query_row(params![sym], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .optional()?,
        conn.prepare_cached(
            "SELECT accession_no, filing_date, updated_at \
             FROM sec_acute_events \
             WHERE symbol = ?1 AND accession_no != '' \
             ORDER BY filing_date DESC, updated_at DESC LIMIT 1",
        )?
        .query_row(params![sym], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .optional()?,
        conn.prepare_cached(
            "SELECT accession_no, filing_date, 0 \
             FROM insider_transactions \
             WHERE symbol = ?1 AND accession_no != '' \
             ORDER BY filing_date DESC, accession_no DESC LIMIT 1",
        )?
        .query_row(params![sym], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .optional()?,
    ];

    let last_synced_accession = acc_candidates
        .into_iter()
        .flatten()
        .max_by(|a, b| {
            a.1.cmp(&b.1)
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| a.0.cmp(&b.0))
        })
        .map(|(acc, _, _)| acc);

    Ok((market_ts, sec_ts, last_synced_accession))
}

fn latest_refinancing_rates_conn(
    conn: &rusqlite::Connection,
    since: &str,
) -> rusqlite::Result<(Option<f64>, Option<f64>, Option<f64>)> {
    let latest = |series_id: &str| -> rusqlite::Result<Option<f64>> {
        Ok(get_macro_series_observations_conn(conn, series_id, since)?
            .last()
            .map(|r| r.value)
            .filter(|v| v.is_finite()))
    };
    let hy = latest("BAMLH0A0HYM2")?;
    let ig = latest("BAMLC0A0CM")?;
    let dgs5 = latest("DGS5")?;
    let treasury_5y = if dgs5.is_some() {
        dgs5
    } else if let Some(dgs10) = latest("DGS10")? {
        Some(dgs10)
    } else {
        match (latest("DFII10")?, latest("T5YIFR")?) {
            (Some(real), Some(infl)) => Some(real + infl),
            _ => None,
        }
    };
    Ok((hy, ig, treasury_5y))
}

fn load_shared_ticker_state_conn(
    conn: &rusqlite::Connection,
    since_date: &str,
    spread_since: &str,
) -> rusqlite::Result<SharedTickerState> {
    let chatter_sync_dates = get_retail_chatter_sync_dates_conn(conn, "apewisdom", since_date)?;
    let today_key = format!("apewisdom:all-stocks:{}:p1", Utc::now().format("%Y-%m-%d"));
    let ape_synced = !chatter_sync_dates.is_empty() || cache_has_key_conn(conn, &today_key)?;
    let (hy_oas_pct, ig_oas_pct, benchmark_5y_treasury_pct) =
        latest_refinancing_rates_conn(conn, spread_since)?;
    Ok(SharedTickerState {
        chatter_sync_dates,
        ape_synced,
        hy_oas_pct,
        ig_oas_pct,
        benchmark_5y_treasury_pct,
    })
}

fn load_ticker_diff_records_conn(
    conn: &rusqlite::Connection,
    symbol: &str,
    baseline: SnapshotSince,
) -> rusqlite::Result<(Option<TickerSnapshotRecord>, Option<TickerSnapshotRecord>)> {
    let Some(current_record) = get_latest_snapshot_conn(conn, symbol)? else {
        return Ok((None, None));
    };
    let Ok(current_date) = NaiveDate::parse_from_str(&current_record.snapshot_date, "%Y-%m-%d")
    else {
        return Ok((Some(current_record), None));
    };
    let previous_record = match baseline {
        SnapshotSince::Last => {
            get_previous_snapshot_conn(conn, symbol, &current_record.snapshot_date)?
        }
        SnapshotSince::Days(days) => {
            if let Some(target_date) = current_date.checked_sub_days(Days::new(days)) {
                let target = target_date.format("%Y-%m-%d").to_string();
                get_snapshot_on_or_before_conn(conn, symbol, &target)?
            } else {
                None
            }
        }
        SnapshotSince::Date(date) if date >= current_date => None,
        SnapshotSince::Date(date) => {
            let target = date.format("%Y-%m-%d").to_string();
            get_snapshot_on_or_before_conn(conn, symbol, &target)?
        }
    };
    Ok((Some(current_record), previous_record))
}

fn build_filing_text_diff_summaries_raw(
    diff_rows: Vec<FilingTextDiffRecord>,
    cik: Option<&str>,
) -> Vec<FilingTextDiffSummary> {
    diff_rows
        .into_iter()
        .map(|row| {
            let mut summary = FilingTextDiffSummary::from(row);
            summary.edgar_url = edgar_filing_index_url(cik, &summary.accession_no);
            summary
        })
        .collect()
}

fn build_filing_text_diff_summaries(
    diff_rows: Vec<FilingTextDiffRecord>,
    cik: Option<&str>,
    q_rows: &[SecXbrlQuarterRecord],
) -> Vec<FilingTextDiffSummary> {
    let mut summaries = build_filing_text_diff_summaries_raw(diff_rows, cik);
    enrich_diff_baselines(&mut summaries, q_rows);
    summaries
}

fn enrich_diff_baselines(diffs: &mut [FilingTextDiffSummary], q_rows: &[SecXbrlQuarterRecord]) {
    let find_period_info = |acc: Option<&str>,
                            filed: Option<&str>,
                            known_pe: Option<&str>,
                            form: &str|
     -> (Option<String>, Option<String>) {
        let matched: Vec<&SecXbrlQuarterRecord> = if form == "10-Q" {
            let quarterly = |r: &&SecXbrlQuarterRecord| r.fiscal_period != "FY";
            let by_acc: Vec<&SecXbrlQuarterRecord> = acc
                .map(|a| {
                    q_rows
                        .iter()
                        .filter(|r| quarterly(r) && r.accession_no.as_deref() == Some(a))
                        .collect()
                })
                .unwrap_or_default();
            if !by_acc.is_empty() {
                by_acc
            } else if let Some(pe) = known_pe {
                q_rows
                    .iter()
                    .filter(|r| quarterly(r) && r.period_end == pe)
                    .collect()
            } else if let Some(f) = filed {
                q_rows
                    .iter()
                    .filter(|r| quarterly(r) && r.filed_date.as_deref() == Some(f))
                    .collect()
            } else {
                Vec::new()
            }
        } else {
            let annual = |r: &&SecXbrlQuarterRecord| {
                r.form == form || (form == "10-K" && r.fiscal_period == "FY")
            };
            let by_acc: Vec<&SecXbrlQuarterRecord> = acc
                .map(|a| {
                    q_rows
                        .iter()
                        .filter(|r| annual(r) && r.accession_no.as_deref() == Some(a))
                        .collect()
                })
                .unwrap_or_default();
            if !by_acc.is_empty() {
                by_acc
            } else if let Some(f) = filed {
                q_rows
                    .iter()
                    .filter(|r| annual(r) && r.filed_date.as_deref() == Some(f))
                    .collect()
            } else {
                Vec::new()
            }
        };

        let pe = matched
            .iter()
            .map(|r| r.period_end.as_str())
            .max()
            .map(str::to_string);
        let fp = if form == "10-Q" {
            pe.as_deref().and_then(|target_pe| {
                let fps: BTreeSet<&str> = matched
                    .iter()
                    .filter(|r| {
                        r.period_end == target_pe
                            && matches!(r.fiscal_period.as_str(), "Q1" | "Q2" | "Q3")
                    })
                    .map(|r| r.fiscal_period.as_str())
                    .collect();
                if fps.len() == 1 {
                    fps.into_iter().next().map(str::to_string)
                } else {
                    None
                }
            })
        } else {
            None
        };
        (pe, fp)
    };

    for d in diffs.iter_mut() {
        let (curr_pe, curr_fp) = find_period_info(
            Some(d.accession_no.as_str()),
            Some(d.filing_date.as_str()),
            d.period_end.as_deref(),
            &d.form,
        );
        if d.period_end.is_none() {
            d.period_end = curr_pe;
        }
        if !matches!(d.form.as_str(), "10-Q" | "10-K") {
            continue;
        }
        let (prev_pe, prev_fp) = find_period_info(
            d.prev_accession.as_deref(),
            d.prev_filing_date.as_deref(),
            None,
            &d.form,
        );
        if d.form == "10-Q" {
            if let (Some(cpe), Some(cfp), Some(ppe), Some(pfp)) = (
                d.period_end.as_deref(),
                curr_fp.as_deref(),
                prev_pe.as_deref(),
                prev_fp.as_deref(),
            ) {
                let curr_label = fiscal_period_label(cpe, cfp, q_rows);
                let prev_label = fiscal_period_label(ppe, pfp, q_rows);
                d.diff_baseline = Some(format!("{curr_label} vs {prev_label}"));
                continue;
            }
            if d.period_end.is_some() || prev_pe.is_some() || d.prev_filing_date.is_some() {
                let prev_filed = d.prev_filing_date.as_deref().unwrap_or("");
                d.diff_baseline = Some(format_diff_baseline(
                    &d.form,
                    d.period_end.as_deref(),
                    &d.filing_date,
                    prev_pe.as_deref(),
                    prev_filed,
                ));
            }
        } else {
            let needs_baseline = d.diff_baseline.as_deref().is_none_or(|b| !b.contains("FY"));
            if needs_baseline && (d.period_end.is_some() || prev_pe.is_some()) {
                let prev_filed = d.prev_filing_date.as_deref().unwrap_or("");
                d.diff_baseline = Some(format_diff_baseline(
                    &d.form,
                    d.period_end.as_deref(),
                    &d.filing_date,
                    prev_pe.as_deref(),
                    prev_filed,
                ));
            }
        }
    }
}

fn select_filing_text_highlights(
    diff_rows: Vec<FilingTextDiffRecord>,
) -> Vec<FilingTextDiffSummary> {
    let mut summaries: Vec<FilingTextDiffSummary> = diff_rows
        .into_iter()
        .map(FilingTextDiffSummary::from)
        .filter(|d| {
            d.is_material
                && (d.modal_hardening_count > 0
                    || d.has_risk_keywords
                    || d.thesis_drift_excerpt.is_some()
                    || d.priority_score > 0.5)
        })
        .collect();
    summaries.sort_by(|a, b| {
        b.priority_score
            .total_cmp(&a.priority_score)
            .then_with(|| b.modal_hardening_count.cmp(&a.modal_hardening_count))
            .then_with(|| b.filing_date.cmp(&a.filing_date))
    });
    summaries.truncate(3);
    summaries
}

fn build_snapshot_diff_report(
    symbol: String,
    since: String,
    current_record: Option<TickerSnapshotRecord>,
    previous_record: Option<TickerSnapshotRecord>,
) -> Result<SnapshotDiffReport> {
    let Some(current_record) = current_record else {
        return Ok(SnapshotDiffReport {
            symbol,
            since,
            status: SnapshotDiffStatus::NoSnapshots,
            current_snapshot_date: None,
            baseline_snapshot_date: None,
            diff: None,
            filing_text_highlights: Vec::new(),
        });
    };
    let current = TickerSnapshot::from_record(current_record)?;
    let _ = NaiveDate::parse_from_str(&current.snapshot_date, "%Y-%m-%d")
        .map_err(|_| CvcError::InvalidArg("stored snapshot has an invalid date".to_string()))?;
    let Some(previous_record) = previous_record else {
        return Ok(SnapshotDiffReport {
            symbol,
            since,
            status: SnapshotDiffStatus::NoBaseline,
            current_snapshot_date: Some(current.snapshot_date),
            baseline_snapshot_date: None,
            diff: None,
            filing_text_highlights: Vec::new(),
        });
    };
    let previous = TickerSnapshot::from_record(previous_record)?;
    let baseline_snapshot_date = previous.snapshot_date.clone();
    let diff = diff_snapshots(&previous, &current);
    Ok(SnapshotDiffReport {
        symbol,
        since,
        status: SnapshotDiffStatus::Ready,
        current_snapshot_date: Some(current.snapshot_date),
        baseline_snapshot_date: Some(baseline_snapshot_date),
        diff: Some(diff),
        filing_text_highlights: Vec::new(),
    })
}

struct TickerDbInputs {
    daily: Vec<DailyMetricRow>,
    wiki_audit: Option<WikiSpikeAuditRecord>,
    txs: Vec<InsiderTxRecord>,
    meta: Option<InsiderSyncMetaRecord>,
    links: Vec<EventLinkRecord>,
    link_snaps: HashMap<i64, Vec<PredictionSnapshotRecord>>,
    quote_rec: Option<MarketQuoteRecord>,
    recs: Vec<AnalystRecommendationRecord>,
    earn_rows: Vec<crate::db::repo::EarningsRecord>,
    earnings: EarningsStats,
    target_period: Option<String>,
    eps_snaps: Vec<EpsEstimateSnapshotRecord>,
    q_rows: Vec<SecXbrlQuarterRecord>,
    daily_prices: Vec<EquityDailyPriceRecord>,
    val_cache: Option<CompanyValuationRecord>,
    issuer_class: IssuerClass,
    raw_filings: Vec<TextEvidenceRecord>,
    raw_vel_rows: Vec<TextEvidenceRecord>,
    vel_source: &'static str,
    chatter_rows: Vec<RetailChatterRecord>,
    raw_headlines: Vec<TextEvidenceRecord>,
    diff_rows: Vec<FilingTextDiffRecord>,
    acute_events: Vec<SecAcuteEventRecord>,
}

fn load_ticker_inputs_and_degraded_conn(
    conn: &rusqlite::Connection,
    ticker: &TickerRecord,
    since_date: &str,
    insider_since_date: &str,
    since_90d_ts: i64,
    include_dossier_extras: bool,
    as_of: Option<&str>,
) -> rusqlite::Result<(TickerDbInputs, Vec<DegradedSource>)> {
    let inputs = load_ticker_inputs_conn(
        conn,
        ticker,
        since_date,
        insider_since_date,
        since_90d_ts,
        ALL_NEWS_SOURCES,
        RSS_NEWS_SOURCES,
        true,
        include_dossier_extras,
        as_of,
    )?;
    let degraded = list_degraded_sources_conn(conn, Some(&ticker.symbol))?;
    Ok((inputs, degraded))
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal single-transaction DB loader for cached ticker state"
)]
fn load_ticker_inputs_conn(
    conn: &rusqlite::Connection,
    ticker: &TickerRecord,
    since_date: &str,
    insider_since_date: &str,
    since_90d_ts: i64,
    news_sources: &[&str],
    rss_sources: &[&str],
    load_link_snaps: bool,
    include_dossier_extras: bool,
    as_of: Option<&str>,
) -> rusqlite::Result<TickerDbInputs> {
    let daily = get_daily_metrics_conn(conn, &ticker.symbol, since_date)?;
    let wiki_audit = get_wiki_spike_audit_conn(conn, &ticker.symbol)?;
    let txs = get_insider_transactions_conn(conn, &ticker.symbol, insider_since_date)?;
    let meta = get_insider_sync_meta_conn(conn, &ticker.symbol)?;
    let links = list_event_links_conn(conn, &ticker.symbol)?;
    let link_snaps = if load_link_snaps && !links.is_empty() {
        let link_ids: Vec<i64> = links.iter().map(|l| l.id).collect();
        let snap_since = Utc::now().timestamp() - 20 * 86_400;
        get_prediction_snapshots_for_links_conn(conn, &link_ids, snap_since)?
    } else {
        HashMap::new()
    };
    let quote_rec = get_market_quote_conn(conn, &ticker.symbol)?;
    let val_cache = get_company_valuation_conn(conn, &ticker.symbol)?;
    let per_share_alignment = crate::stats::detect_vendor_per_share_alignment(
        quote_rec.as_ref().map(|q| q.price),
        val_cache.as_ref(),
    );
    let recs = get_analyst_recommendations_conn(conn, &ticker.symbol, 6)?;
    let earn_rows = get_earnings_records_conn(conn, &ticker.symbol)?;
    let earnings = compute_earnings_stats_with_alignment(&earn_rows, as_of, per_share_alignment);
    let target_period = earnings
        .upcoming
        .as_ref()
        .map(|u| match (u.year, u.quarter) {
            (Some(y), Some(q)) => format!("{y}Q{q}"),
            _ => u.date.clone(),
        })
        .or_else(|| {
            get_latest_eps_estimate_target_period_conn(conn, &ticker.symbol)
                .ok()
                .flatten()
        });
    let eps_snaps = match target_period.as_deref() {
        Some(tp) => get_eps_estimate_snapshots_conn(conn, &ticker.symbol, tp)?,
        None => Vec::new(),
    };
    let q_rows = get_sec_xbrl_quarters_conn(conn, &ticker.symbol, 64)?;
    let daily_prices = get_equity_daily_prices_conn(conn, &ticker.symbol, 1900)?;
    let issuer_class = get_issuer_class_conn(conn, &ticker.symbol)?
        .and_then(|label| IssuerClass::from_label(&label))
        .unwrap_or_default();
    let raw_filings = query_text_evidence_conn(conn, &ticker.symbol, &["sec_filing"], None, 8)?;
    let raw_finnhub_news =
        query_text_evidence_conn(conn, &ticker.symbol, &["finnhub"], Some(since_90d_ts), 3000)?;
    let (raw_vel_rows, vel_source) = if raw_finnhub_news.is_empty() {
        (
            query_text_evidence_conn(conn, &ticker.symbol, rss_sources, Some(since_90d_ts), 1000)?,
            "rss_local",
        )
    } else {
        (raw_finnhub_news, "finnhub")
    };
    let chatter_rows = get_retail_chatter_daily_conn(conn, &ticker.symbol, since_date)?;
    let acute_events = list_sec_acute_events_conn(conn, &ticker.symbol, insider_since_date, 200)?;
    let raw_headlines = if include_dossier_extras {
        query_text_evidence_conn(conn, &ticker.symbol, news_sources, None, 48)?
    } else {
        Vec::new()
    };
    // Filing diffs are a cheap local read; triage needs them in scan and dossier alike.
    let diff_rows = list_filing_text_diffs_conn(conn, &ticker.symbol, 16)?;
    Ok(TickerDbInputs {
        daily,
        wiki_audit,
        txs,
        meta,
        links,
        link_snaps,
        quote_rec,
        recs,
        earn_rows,
        earnings,
        target_period,
        eps_snaps,
        q_rows,
        daily_prices,
        val_cache,
        issuer_class,
        raw_filings,
        raw_vel_rows,
        vel_source,
        chatter_rows,
        raw_headlines,
        diff_rows,
        acute_events,
    })
}

#[must_use]
fn is_crowd_telemetry_degraded(degraded_sources: &[DegradedSource]) -> bool {
    degraded_sources.iter().any(|d| {
        d.known_source()
            .is_some_and(super::UpstreamSource::is_retail_attention_telemetry)
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal state assembly joins pre-loaded DB slices and sync error context"
)]
fn assemble_ticker_state(
    ticker: &TickerRecord,
    mut inputs: TickerDbInputs,
    shared: &SharedTickerState,
    linked_market_rows: Vec<LinkedMarketStats>,
    now_ts: i64,
    today_str: &str,
    degraded_sources: &[DegradedSource],
    errors: &[SourceErrorRecord],
    finnhub_configured: bool,
) -> (ComputedTickerState, Vec<InsiderTxRecord>) {
    let mut wiki = compute_wiki_stats(
        &inputs.daily,
        ticker.wiki_slug.clone(),
        &ticker.symbol,
        &ticker.name,
    );
    let short_volume = compute_finra_short_stats(&inputs.daily);

    let mut insiders =
        compute_insider_stats(&inputs.txs, ticker.cik.is_some(), short_volume.sample_days);
    apply_insider_sync_meta(&mut insiders, inputs.meta.as_ref());
    insiders.latest_edgar_url = insiders
        .latest_accession_no
        .as_deref()
        .and_then(|acc| edgar_filing_index_url(ticker.cik.as_deref(), acc));

    let prediction_markets = compute_prediction_markets_stats(&linked_market_rows);
    let quote = compute_quote_stats(inputs.quote_rec.as_ref());
    let analyst_ratings = compute_analyst_rating_stats(&inputs.recs);
    let per_share_alignment = crate::stats::detect_vendor_per_share_alignment(
        inputs.quote_rec.as_ref().map(|q| q.price),
        inputs.val_cache.as_ref(),
    );
    let eps_revisions = compute_eps_revision_stats_with_alignment(
        &inputs.eps_snaps,
        inputs.target_period.as_deref(),
        per_share_alignment,
    );
    let sec_fundamentals = compute_sec_fundamentals_stats(&inputs.q_rows);
    let valuation = compute_valuation_stats_with_history(
        inputs.quote_rec.as_ref(),
        inputs.val_cache.as_ref(),
        &inputs.q_rows,
        inputs.issuer_class,
        &inputs.earn_rows,
        &inputs.daily_prices,
    );
    let diff_rows = std::mem::take(&mut inputs.diff_rows);
    let filing_text_diffs =
        build_filing_text_diff_summaries(diff_rows, ticker.cik.as_deref(), &inputs.q_rows);
    let periodic_filings = collect_periodic_filing_refs(
        &inputs.q_rows,
        &filing_text_diffs,
        Some(&inputs.raw_filings),
    );
    let has_restatement_disclosure = diffs_have_restatement_disclosure(&filing_text_diffs);
    let (forensics, expectations, capital) = compute_fundamental_stats(
        valuation.market_cap_usd,
        inputs.quote_rec.as_ref(),
        &inputs.q_rows,
        inputs.issuer_class,
        ticker.cik.as_deref(),
        FundamentalContextInputs {
            rates: (
                shared.hy_oas_pct,
                shared.ig_oas_pct,
                shared.benchmark_5y_treasury_pct,
            ),
            acute_events: &inputs.acute_events,
            as_of_date: Some(today_str),
            periodic_filings: &periodic_filings,
            has_restatement_disclosure,
        },
    );

    let filing_dates_items: Vec<(String, String)> = inputs
        .raw_filings
        .iter()
        .filter_map(|r| {
            let d = DateTime::from_timestamp(r.published_at, 0)?
                .format("%Y-%m-%d")
                .to_string();
            Some((d, r.title_or_text.clone()))
        })
        .collect();
    let recent_filings = build_recent_filings_stats(inputs.raw_filings);

    let vel_rows: Vec<TextEvidenceRecord> = inputs
        .raw_vel_rows
        .into_iter()
        .filter(|r| headline_matches_ticker(&r.title_or_text, &ticker.symbol, Some(&ticker.name)))
        .collect();
    let news_velocity = compute_news_velocity_stats(
        &vel_rows,
        inputs.vel_source,
        &ticker.symbol,
        &ticker.name,
        &filing_dates_items,
        now_ts,
        Some(ticker.added_at),
    );

    let retail_chatter = compute_retail_chatter_stats(
        &inputs.chatter_rows,
        &shared.chatter_sync_dates,
        shared.ape_synced,
    );

    let upcoming_earnings_date = inputs.earnings.upcoming.as_ref().map(|u| u.date.as_str());
    let has_fin_comove = detect_financial_co_movement(
        &inputs.daily,
        inputs.quote_rec.as_ref(),
        &news_velocity,
        &filing_dates_items,
        upcoming_earnings_date,
        wiki.as_of.as_deref(),
    );
    apply_wiki_spike_filter(&mut wiki, inputs.wiki_audit.as_ref(), has_fin_comove);

    let q_slice = &inputs.q_rows[..inputs.q_rows.len().min(4)];
    let forensic_summary = compute_forensic_summary(ForensicSummaryInput {
        issuer_class: inputs.issuer_class,
        valuation: &valuation,
        forensics: &forensics,
        expectations: &expectations,
        capital: &capital,
        xbrl_rows: q_slice,
        acute_events: &inputs.acute_events,
        periodic_filings: &periodic_filings,
        filing_text_diffs: &filing_text_diffs,
        as_of: Some(today_str),
    });
    let (confidence_cap, _) = compute_confidence_cap_with_reasons(
        &ConfidenceCapStatuses {
            valuation: valuation.status,
            sec_fundamentals: sec_fundamentals.status,
            insiders: insiders.status,
            short_volume: short_volume.status,
            quote: quote.status,
            analyst_ratings: analyst_ratings.status,
            news_velocity: news_velocity.status,
            wiki: wiki.status,
        },
        errors,
        degraded_sources,
        finnhub_configured,
    );
    let diff_gate_inputs = filing_diff_gate_inputs(&filing_text_diffs);

    let latest_total_assets_usd = inputs
        .q_rows
        .iter()
        .filter(|r| r.total_assets_usd.is_some_and(|v| v.is_finite() && v > 0.0))
        .max_by(|a, b| a.period_end.cmp(&b.period_end))
        .and_then(|r| r.total_assets_usd);

    let flag_inputs = EmpiricalFlagInputs {
        wiki: Some(&wiki),
        finra: Some(&short_volume),
        insiders: Some(&insiders),
        prediction_markets: Some(&prediction_markets),
        analyst_ratings: Some(&analyst_ratings),
        news_velocity: Some(&news_velocity),
        retail_chatter: Some(&retail_chatter),
        valuation: Some(&valuation),
        eps_revisions: Some(&eps_revisions),
        forensics: Some(&forensics),
        capital: Some(&capital),
        acute_events: Some(&inputs.acute_events),
        periodic_filings: Some(&periodic_filings),
        filing_diffs: Some(&diff_gate_inputs),
        quote: Some(&quote),
        total_assets_usd: latest_total_assets_usd,
        as_of: Some(today_str),
        crowd_telemetry_degraded: is_crowd_telemetry_degraded(degraded_sources),
        confidence_cap: Some(confidence_cap),
    };
    let contrarian_regime = classify_contrarian_regime(&flag_inputs);
    let empirical_flags = evaluate_empirical_flags_with_regime(&flag_inputs, &contrarian_regime);

    (
        ComputedTickerState {
            wiki,
            news_velocity,
            retail_chatter,
            insiders,
            short_volume,
            prediction_markets,
            linked_market_rows,
            quote,
            valuation,
            analyst_ratings,
            eps_revisions,
            earnings: inputs.earnings,
            sec_fundamentals,
            recent_filings,
            issuer_class: inputs.issuer_class,
            forensics,
            expectations,
            capital,
            filing_text_diffs,
            forensic_summary,
            contrarian_regime,
            empirical_flags,
        },
        inputs.txs,
    )
}

#[derive(Clone, Copy)]
enum SnapshotSince {
    Last,
    Days(u64),
    Date(NaiveDate),
}

pub fn validate_snapshot_since(raw: Option<&str>) -> Result<()> {
    parse_snapshot_since(raw).map(|_| ())
}

fn parse_snapshot_since(raw: Option<&str>) -> Result<(String, SnapshotSince)> {
    let raw = raw.unwrap_or("last").trim();
    if raw.eq_ignore_ascii_case("last") {
        return Ok(("last".to_string(), SnapshotSince::Last));
    }
    if let Some(days) = raw.strip_suffix('d').or_else(|| raw.strip_suffix('D')) {
        let days = days
            .parse::<u64>()
            .ok()
            .filter(|days| *days > 0)
            .ok_or_else(|| {
                CvcError::InvalidArg(format!(
                    "invalid since '{raw}'; expected last, 7d, 30d, or YYYY-MM-DD"
                ))
            })?;
        return Ok((format!("{days}d"), SnapshotSince::Days(days)));
    }
    let date = NaiveDate::parse_from_str(raw, "%Y-%m-%d").map_err(|_| {
        CvcError::InvalidArg(format!(
            "invalid since '{raw}'; expected last, 7d, 30d, or YYYY-MM-DD"
        ))
    })?;
    Ok((raw.to_string(), SnapshotSince::Date(date)))
}

fn build_snapshot_metrics(state: &ComputedTickerState) -> SnapshotMetrics {
    let prediction_probabilities = state
        .linked_market_rows
        .iter()
        .filter_map(|market| {
            market
                .yes_prob_pct
                .filter(|value| value.is_finite())
                .map(|value| {
                    (
                        format!("{}:{}", market.venue, market.external_id),
                        if value == 0.0 { 0.0 } else { value },
                    )
                })
        })
        .collect();
    SnapshotMetrics {
        pe_ttm: state.valuation.pe_ttm,
        ev_ebitda: state.valuation.ev_ebitda,
        fcf_yield_pct: state.valuation.fcf_yield_pct,
        operating_margin_ttm_pct: state.valuation.operating_margin_ttm_pct,
        net_cash_pct_mcap: state.valuation.net_cash_pct_mcap,
        yoy_revenue_growth_pct: state.sec_fundamentals.yoy_revenue_growth_pct,
        insider_net_30d_usd: state.insiders.net_30d_usd,
        latest_form4_accession: state.insiders.latest_accession_no.clone(),
        latest_10q_accession: state.recent_filings.latest_10q_accession.clone(),
        latest_10k_accession: state.recent_filings.latest_10k_accession.clone(),
        attention_z_score: state.wiki.log_z_score.or(state.wiki.log_mad_z),
        retail_chatter_z_score: state.retail_chatter.mentions_log_mad_z,
        news_velocity_z_score: state.news_velocity.log_mad_z,
        prediction_probabilities,
    }
}

fn build_recent_filings_stats(rows: Vec<TextEvidenceRecord>) -> RecentFilingsStats {
    if rows.is_empty() {
        return RecentFilingsStats {
            status: MetricStatus::Missing,
            reason: Some("no recent material SEC filings cached".to_string()),
            as_of: None,
            latest_10q_accession: None,
            latest_10k_accession: None,
            items: None,
        };
    }

    let latest_10q_accession = latest_filing_identifier(&rows, "10-Q");
    let latest_10k_accession = latest_filing_identifier(&rows, "10-K");
    let mut table_rows = Vec::with_capacity(rows.len());
    let mut latest_date: Option<String> = None;
    for r in rows {
        let date = DateTime::from_timestamp(r.published_at, 0).map_or_else(
            || "unknown".to_string(),
            |dt| dt.format("%Y-%m-%d").to_string(),
        );
        if latest_date.is_none() && date != "unknown" {
            latest_date = Some(date.clone());
        }
        table_rows.push(vec![
            json!(date),
            json!(clean_snippet(&r.title_or_text, 200)),
            json!(r.url),
        ]);
    }

    RecentFilingsStats {
        status: MetricStatus::Ok,
        reason: None,
        as_of: latest_date,
        latest_10q_accession,
        latest_10k_accession,
        items: Some(CompactTable::new(&["date", "summary", "url"], table_rows)),
    }
}

fn latest_filing_identifier(rows: &[TextEvidenceRecord], form: &str) -> Option<String> {
    rows.iter()
        .filter(|row| row.source == "sec_filing")
        .find(|row| {
            row.title_or_text
                .get(..form.len())
                .is_some_and(|prefix| prefix == form)
        })
        .map(|row| row.id.clone())
}

/// Deterministically strips HTML and inline URLs from text, groups retained articles into story
/// clusters, selects one representative per cluster, ranks clusters by parameter-free Borda Count
/// (`rank_publishers + rank_recency`), and assigns sequential IDs (`H1..`) to untrusted headlines.
/// Original article URLs remain in the separate `url` column.
#[must_use]
pub fn build_untrusted_text_table(
    rows: Vec<TextEvidenceRecord>,
    id_prefix: &str,
    max_items: usize,
) -> (CompactTable, usize, Option<String>, BTreeSet<String>) {
    build_untrusted_text_table_with_company(rows, id_prefix, max_items, None)
}

fn build_untrusted_text_table_with_company(
    rows: Vec<TextEvidenceRecord>,
    id_prefix: &str,
    max_items: usize,
    company_name: Option<&str>,
) -> (CompactTable, usize, Option<String>, BTreeSet<String>) {
    struct RetainedHeadline {
        record: TextEvidenceRecord,
        cleaned: String,
        raw_norm: String,
        raw_tokens: BTreeSet<String>,
        cluster_norm: String,
        cluster_tokens: BTreeSet<String>,
        canonical_url: Option<String>,
        publisher: String,
        google_syndicated: bool,
    }

    struct HeadlineCluster {
        latest_published_at: i64,
        canonical_urls: BTreeSet<String>,
        cluster_norm: String,
        cluster_tokens: BTreeSet<String>,
        publishers: BTreeSet<String>,
        raw_count: usize,
        representative: RetainedHeadline,
    }

    if rows.is_empty() || max_items == 0 {
        return (
            CompactTable::new(&["id", "date", "source", "text", "url"], Vec::new()),
            0,
            None,
            BTreeSet::new(),
        );
    }

    let company_tokens: Option<BTreeSet<String>> = company_name
        .map(|name| {
            name.to_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|t| t.len() >= 3)
                .map(String::from)
                .collect::<BTreeSet<String>>()
        })
        .filter(|set| !set.is_empty());

    let mut retained: Vec<RetainedHeadline> = Vec::with_capacity(rows.len());
    for record in rows {
        let stripped = clean_snippet(&record.title_or_text, usize::MAX);
        let cleaned = crate::cli_format::truncate_words(&stripped, 220);
        if cleaned.is_empty() {
            continue;
        }

        let (raw_norm, raw_tokens) =
            crate::sources::normalize_headline_tokens(&cleaned, None, None, false);
        if raw_norm.is_empty() {
            continue;
        }

        let sym_low = record.symbol.trim().to_lowercase();
        let (cluster_norm, cluster_tokens) = {
            let (n, t) = crate::sources::normalize_headline_tokens(
                &cleaned,
                (!sym_low.is_empty()).then_some(sym_low.as_str()),
                company_tokens.as_ref(),
                true,
            );
            if n.is_empty() {
                (raw_norm.clone(), raw_tokens.clone())
            } else {
                (n, t)
            }
        };

        let canonical_url = record
            .url
            .as_deref()
            .and_then(crate::sources::canonicalize_news_url);
        let publisher = extract_publisher_name(&stripped, &record.source);
        let google_syndicated = is_google_syndicated(&record.source, record.url.as_deref());

        retained.push(RetainedHeadline {
            record,
            cleaned,
            raw_norm,
            raw_tokens,
            cluster_norm,
            cluster_tokens,
            canonical_url,
            publisher,
            google_syndicated,
        });
    }

    if retained.is_empty() {
        return (
            CompactTable::new(&["id", "date", "source", "text", "url"], Vec::new()),
            0,
            None,
            BTreeSet::new(),
        );
    }

    // Canonical chronological order so clustering is invariant to input ordering.
    retained.sort_by(|a, b| {
        a.record
            .published_at
            .cmp(&b.record.published_at)
            .then_with(|| a.google_syndicated.cmp(&b.google_syndicated))
            .then_with(|| a.record.source.cmp(&b.record.source))
            .then_with(|| a.record.id.cmp(&b.record.id))
    });

    let rep_priority_cmp = |a: &RetainedHeadline, b: &RetainedHeadline| {
        a.google_syndicated
            .cmp(&b.google_syndicated)
            .then_with(|| b.record.published_at.cmp(&a.record.published_at))
            .then_with(|| a.record.source.cmp(&b.record.source))
            .then_with(|| a.record.id.cmp(&b.record.id))
    };

    let mut clusters: Vec<HeadlineCluster> = Vec::new();
    for item in retained {
        let matched_idx = clusters.iter().rposition(|c| {
            if (item.record.published_at - c.latest_published_at).abs() > STORY_CLUSTER_WINDOW_SECS
            {
                return false;
            }
            if let Some(u) = item.canonical_url.as_deref()
                && c.canonical_urls.contains(u)
            {
                return true;
            }
            crate::sources::is_duplicate_headline(
                &c.cluster_norm,
                &c.cluster_tokens,
                &item.cluster_norm,
                &item.cluster_tokens,
                STORY_CLUSTER_JACCARD_THRESHOLD,
                STORY_CLUSTER_MIN_TOKENS,
                Some(STORY_CLUSTER_CONTAINMENT_THRESHOLD),
            )
        });

        if let Some(idx) = matched_idx {
            let c = &mut clusters[idx];
            c.raw_count += 1;
            c.latest_published_at = c.latest_published_at.max(item.record.published_at);
            c.publishers.insert(item.publisher.clone());
            if let Some(u) = item.canonical_url.clone() {
                c.canonical_urls.insert(u);
            }
            if rep_priority_cmp(&item, &c.representative) == std::cmp::Ordering::Less {
                c.representative = item;
            }
        } else {
            let mut publishers = BTreeSet::new();
            publishers.insert(item.publisher.clone());
            let mut canonical_urls = BTreeSet::new();
            if let Some(u) = item.canonical_url.clone() {
                canonical_urls.insert(u);
            }
            clusters.push(HeadlineCluster {
                latest_published_at: item.record.published_at,
                canonical_urls,
                cluster_norm: item.cluster_norm.clone(),
                cluster_tokens: item.cluster_tokens.clone(),
                publishers,
                raw_count: 1,
                representative: item,
            });
        }
    }

    let publisher_counts: Vec<usize> = clusters.iter().map(|c| c.publishers.len()).collect();
    let latest_timestamps: Vec<i64> = clusters.iter().map(|c| c.latest_published_at).collect();
    let rank_publishers = competition_ranks_desc(&publisher_counts);
    let rank_recency = competition_ranks_desc(&latest_timestamps);

    let mut ranked_indices: Vec<usize> = (0..clusters.len()).collect();
    ranked_indices.sort_by(|&a, &b| {
        let borda_a = rank_publishers[a] + rank_recency[a];
        let borda_b = rank_publishers[b] + rank_recency[b];
        borda_a
            .cmp(&borda_b)
            .then_with(|| {
                clusters[b]
                    .latest_published_at
                    .cmp(&clusters[a].latest_published_at)
            })
            .then_with(|| {
                clusters[a]
                    .representative
                    .record
                    .source
                    .cmp(&clusters[b].representative.record.source)
            })
            .then_with(|| {
                clusters[a]
                    .representative
                    .record
                    .id
                    .cmp(&clusters[b].representative.record.id)
            })
    });

    let mut kept_rows: Vec<Vec<serde_json::Value>> = Vec::new();
    let mut seen_token_sets: Vec<(String, BTreeSet<String>)> = Vec::new();
    let mut deduped = 0usize;
    let mut latest_date: Option<String> = None;
    let mut sources: BTreeSet<String> = BTreeSet::new();

    for idx in ranked_indices {
        let cluster = &clusters[idx];
        let rep = &cluster.representative;

        let is_dup = seen_token_sets.iter().any(|(prev_norm, prev_set)| {
            crate::sources::is_duplicate_headline(
                prev_norm,
                prev_set,
                &rep.raw_norm,
                &rep.raw_tokens,
                0.75,
                1,
                None,
            )
        });
        if is_dup {
            deduped += cluster.raw_count;
            continue;
        }

        if kept_rows.len() >= max_items {
            break;
        }

        deduped += cluster.raw_count.saturating_sub(1);

        let date = DateTime::from_timestamp(rep.record.published_at, 0).map_or_else(
            || "unknown".to_string(),
            |dt| dt.format("%Y-%m-%d").to_string(),
        );
        if date != "unknown" {
            latest_date = match latest_date {
                Some(cur) if cur >= date => Some(cur),
                _ => Some(date.clone()),
            };
        }
        sources.insert(rep.record.source.clone());
        seen_token_sets.push((rep.raw_norm.clone(), rep.raw_tokens.clone()));

        let stable_id = format!("{id_prefix}{}", kept_rows.len() + 1);
        kept_rows.push(vec![
            json!(stable_id),
            json!(date),
            json!(rep.record.source),
            json!(rep.cleaned),
            json!(rep.record.url),
        ]);
    }

    let table = CompactTable::new(&["id", "date", "source", "text", "url"], kept_rows);
    (table, deduped, latest_date, sources)
}

fn is_google_syndicated(source: &str, url: Option<&str>) -> bool {
    source.eq_ignore_ascii_case("google_news")
        || url.is_some_and(|u| u.to_ascii_lowercase().contains("://news.google.com/"))
}

/// Computes 1-based standard competition ranks (e.g. `1, 1, 3`) for values ordered descending.
fn competition_ranks_desc<T: Ord>(values: &[T]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by(|&a, &b| values[b].cmp(&values[a]));
    let mut ranks = vec![0usize; values.len()];
    for (pos, &idx) in order.iter().enumerate() {
        if pos > 0 && values[idx] == values[order[pos - 1]] {
            ranks[idx] = ranks[order[pos - 1]];
        } else {
            ranks[idx] = pos + 1;
        }
    }
    ranks
}

pub(super) struct SharedTickerState {
    chatter_sync_dates: Vec<String>,
    ape_synced: bool,
    hy_oas_pct: Option<f64>,
    ig_oas_pct: Option<f64>,
    benchmark_5y_treasury_pct: Option<f64>,
}

struct ComputedTickerState {
    wiki: WikiStats,
    news_velocity: NewsVelocityStats,
    retail_chatter: RetailChatterStats,
    insiders: InsiderStats,
    short_volume: FinraShortStats,
    prediction_markets: PredictionMarketsStats,
    linked_market_rows: Vec<LinkedMarketStats>,
    quote: MarketQuoteStats,
    valuation: ValuationStats,
    analyst_ratings: AnalystRatingStats,
    eps_revisions: EpsRevisionStats,
    earnings: EarningsStats,
    sec_fundamentals: SecFundamentalsStats,
    recent_filings: RecentFilingsStats,
    issuer_class: IssuerClass,
    forensics: ForensicsStats,
    expectations: MetricValue<ExpectationsStats>,
    capital: CapitalStats,
    filing_text_diffs: Vec<FilingTextDiffSummary>,
    forensic_summary: ForensicSummary,
    contrarian_regime: ContrarianRegimeAssessment,
    empirical_flags: Vec<String>,
}

fn sort_rows_by_f64(
    rows: &mut [WatchlistScanRow],
    key: impl Fn(&WatchlistScanRow) -> Option<f64>,
    descending: bool,
) {
    rows.sort_by(|a, b| match (key(a), key(b)) {
        (Some(av), Some(bv)) => {
            let ord = av.total_cmp(&bv);
            if descending { ord.reverse() } else { ord }
        }
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
}

#[cfg(test)]
mod tests {
    use super::{evaluate_ticker_freshness, is_crowd_telemetry_degraded};
    use crate::service::{DegradedSource, SourceFailureKind, UpstreamSource};

    #[test]
    fn triage_predicate_covers_flags_gate_and_material_filing_diffs() {
        use super::triage_bucket_for;
        use crate::service::FilingTextDiffSummary;
        use crate::stats::TriageBucket;

        let diff: FilingTextDiffSummary = serde_json::from_value(serde_json::json!({
            "form": "10-K",
            "period_key": "FY2025",
            "item_code": "risk_factors",
            "filing_date": "2026-02-01",
            "accession_no": "0000000000-26-000001",
            "added_paragraphs": 3,
            "removed_paragraphs": 1,
            "extraction_confidence": "full",
            "is_material": true,
            "has_risk_keywords": true
        }))
        .unwrap();
        let mut non_material = diff.clone();
        non_material.is_material = false;

        assert_eq!(
            triage_bucket_for(&[], false, &[]),
            TriageBucket::QuietThesisIntact
        );
        assert_eq!(
            triage_bucket_for(&["chronic_dilution".into()], false, &[]),
            TriageBucket::ActionReviewRequired
        );
        assert_eq!(
            triage_bucket_for(&[], true, &[]),
            TriageBucket::ActionReviewRequired,
            "value-trap gate must force review even without flags"
        );
        assert_eq!(
            triage_bucket_for(&[], false, std::slice::from_ref(&diff)),
            TriageBucket::ActionReviewRequired,
            "material risk-keyword diff must force review even without flags"
        );
        assert_eq!(
            triage_bucket_for(&[], false, std::slice::from_ref(&non_material)),
            TriageBucket::QuietThesisIntact,
            "non-material diffs must not force review"
        );

        let mut quiet_truncated = non_material;
        quiet_truncated.is_material = true;
        quiet_truncated.has_risk_keywords = false;
        quiet_truncated.extraction_confidence = "truncated_head".into();
        assert_eq!(
            triage_bucket_for(&[], false, std::slice::from_ref(&quiet_truncated)),
            TriageBucket::ActionReviewRequired,
            "quiet truncated_head diff must force review fail-closed"
        );
    }

    #[test]
    fn earnings_reference_date_preserves_eastern_amc_window_past_utc_midnight() {
        use chrono::{TimeZone, Utc};

        let just_after_utc_midnight = Utc.with_ymd_and_hms(2026, 8, 2, 1, 0, 0).unwrap();
        assert_eq!(
            super::earnings_reference_date(just_after_utc_midnight),
            "2026-08-01"
        );

        let after_eastern_midnight = Utc.with_ymd_and_hms(2026, 8, 2, 6, 0, 0).unwrap();
        assert_eq!(
            super::earnings_reference_date(after_eastern_midnight),
            "2026-08-02"
        );
    }

    #[test]
    fn equity_divergence_context_buckets_every_empirical_flag() {
        use super::compute_equity_divergence_context;
        use crate::stats::EmpiricalFlag;

        let flags: Vec<String> = EmpiricalFlag::ALL
            .iter()
            .map(|f| f.as_str().to_string())
            .collect();
        let ctx = compute_equity_divergence_context(&flags, None);
        let bucketed = ctx
            .crowd_attention_flags
            .iter()
            .chain(ctx.positioning_flags.iter())
            .chain(ctx.valuation_consensus_flags.iter())
            .chain(ctx.forensic_trap_flags.iter())
            .chain(ctx.quality_moat_flags.iter())
            .count();
        assert_eq!(
            bucketed,
            flags.len(),
            "every empirical flag must land in a divergence bucket"
        );
        for f in ["buyback_mirage", "uncovered_payout", "refinancing_cliff"] {
            assert!(
                ctx.forensic_trap_flags.iter().any(|s| s == f),
                "{f} must be surfaced as a forensic trap flag"
            );
        }
    }

    #[test]
    fn zero_ttl_marks_fresh_timestamps_stale() {
        let now_ts = 1_800_000_000i64;
        let (_, _, _, is_stale) =
            evaluate_ticker_freshness(Some(now_ts), Some(now_ts), now_ts, 0.0, 168.0);
        assert!(is_stale, "0h market TTL must mark cached entries stale");

        let (_, _, _, is_sec_stale) =
            evaluate_ticker_freshness(Some(now_ts), Some(now_ts), now_ts, 24.0, 0.0);
        assert!(is_sec_stale, "0h SEC TTL must mark cached entries stale");
    }

    #[test]
    fn crowd_telemetry_degradation_uses_exhaustive_retail_attention_classification() {
        let mk = |name: &str| DegradedSource {
            source_name: name.to_string(),
            last_good_sync_utc: None,
            failure_kind: SourceFailureKind::CircuitOpen,
        };
        assert!(is_crowd_telemetry_degraded(&[mk(
            UpstreamSource::ApeWisdom.as_str()
        )]));
        assert!(is_crowd_telemetry_degraded(&[mk(
            UpstreamSource::Wikipedia.as_str()
        )]));
        assert!(!is_crowd_telemetry_degraded(&[
            mk(UpstreamSource::SeekingAlpha.as_str()),
            mk(UpstreamSource::GoogleNews.as_str()),
            mk(UpstreamSource::FinnhubNews.as_str()),
            mk(UpstreamSource::Edgar.as_str()),
            mk("unknown_legacy_source"),
        ]));
    }
}
