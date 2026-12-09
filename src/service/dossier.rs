use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Days, Duration, NaiveDate, Utc};
use serde_json::json;

use crate::db::repo::{
    FilingTextDiffRecord, MarketQuoteRecord, SecXbrlQuarterRecord, TextEvidenceRecord, TickerRecord,
};
use crate::error::{CvcError, Result, SourceErrorRecord};
use crate::sources::{clean_snippet, headline_matches_ticker};
use crate::stats::{
    AnalystRatingStats, CapitalInput, CapitalStats, CompactTable, EarningsStats,
    EmpiricalFlagInputs, EpsRevisionStats, ExpectationsStats, FinraShortStats, ForensicsInput,
    ForensicsStats, InsiderStats, IssuerClass, LinkedMarketStats, MarketQuoteStats, MetricStatus,
    MetricValue, NewsVelocityStats, PredictionMarketsStats, RecentFilingsStats, RetailChatterStats,
    STORY_CLUSTER_CONTAINMENT_THRESHOLD, STORY_CLUSTER_JACCARD_THRESHOLD, STORY_CLUSTER_MIN_TOKENS,
    STORY_CLUSTER_WINDOW_SECS, SecFundamentalsStats, SnapshotDiff, SnapshotDiffReport,
    SnapshotDiffStatus, SuppressedMetric, ValuationStats, WikiStats, apply_insider_sync_meta,
    apply_wiki_spike_filter, compute_analyst_rating_stats, compute_capital, compute_earnings_stats,
    compute_eps_revision_stats, compute_expectations, compute_finra_short_stats, compute_forensics,
    compute_insider_stats, compute_news_velocity_stats, compute_prediction_markets_stats,
    compute_quote_stats, compute_retail_chatter_stats, compute_sec_fundamentals_stats,
    compute_valuation_stats_for_issuer, compute_wiki_stats, detect_financial_co_movement,
    diff_snapshots, evaluate_empirical_flags, extract_publisher_name, fcf_cagr_5y, fcf_provenance,
    round2, ttm_fcf_usd,
};

use super::{
    AttentionDimension, CvcService, DimensionCaveat, DimensionDegradation, DossierCompleteness,
    EquityDivergenceContext, FilingTextDiffSummary, ForensicSummary, FundamentalContext,
    MarketContext, NarrativeDimension, SnapshotMetrics, TICKER_DOSSIER_SCHEMA, TickerDossier,
    TickerSnapshot, UNTRUSTED_TEXT_BOUNDARY, UntrustedTextBlock, WatchlistScanRow,
    normalize_symbol,
};

/// Computes the three fundamental stat blocks shared by the dossier and the
/// standalone `get_fundamental_forensics` reader.
fn compute_fundamental_stats(
    market_cap_usd: Option<f64>,
    quote_rec: Option<&MarketQuoteRecord>,
    q_rows: &[SecXbrlQuarterRecord],
    issuer_class: IssuerClass,
    cik: Option<&str>,
    hy_oas_pct: Option<f64>,
    ig_oas_pct: Option<f64>,
) -> (ForensicsStats, MetricValue<ExpectationsStats>, CapitalStats) {
    let forensics = compute_forensics(ForensicsInput {
        rows: q_rows,
        issuer: issuer_class,
        cik,
    });
    // Match equity valuation (market cap) to levered equity FCF (OCF - |CapEx|)
    // and equity hurdle rates (10%/12%).
    let expectations = compute_expectations(
        market_cap_usd,
        ttm_fcf_usd(q_rows),
        fcf_cagr_5y(q_rows),
        issuer_class,
        fcf_provenance(q_rows, cik),
    );
    let capital = compute_capital(CapitalInput {
        quote: quote_rec,
        rows: q_rows,
        issuer: issuer_class,
        cik,
        hy_oas_pct,
        ig_oas_pct,
    });
    (forensics, expectations, capital)
}

fn build_filing_diff_summaries(rows: Vec<FilingTextDiffRecord>) -> Vec<FilingTextDiffSummary> {
    rows.into_iter()
        .map(|r| FilingTextDiffSummary {
            form: r.form,
            period_key: r.period_key,
            item_code: r.item_code,
            filing_date: r.filing_date,
            accession_no: r.accession_no,
            prev_accession: r.prev_accession,
            added_paragraphs: r.added_paragraphs,
            removed_paragraphs: r.removed_paragraphs,
            jaccard_churn: r.jaccard_churn,
            risk_keywords: r.risk_keywords,
            excerpt: r.excerpt,
            extraction_confidence: r.extraction_confidence,
        })
        .collect()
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
    empirical_flags: &'a [String],
    filing_text_diffs: &'a [FilingTextDiffSummary],
}

fn compute_forensic_summary(input: ForensicSummaryInput<'_>) -> ForensicSummary {
    let ForensicSummaryInput {
        issuer_class,
        valuation,
        forensics,
        expectations,
        capital,
        xbrl_rows,
        empirical_flags,
        filing_text_diffs,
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
    let total_assets_usd = latest_bs
        .and_then(|r| r.total_assets_usd)
        .filter(|v| v.is_finite() && *v > 0.0);

    let operating_lease_pct_debt = match (operating_lease_usd, total_debt_usd) {
        (Some(lease), Some(debt)) => Some(round2((lease / debt) * 100.0)),
        _ => None,
    };
    let material_leases = operating_lease_pct_debt.is_some_and(|pct| pct >= 25.0)
        || match (operating_lease_usd, total_assets_usd) {
            (Some(lease), Some(assets)) => (lease / assets) >= 0.10,
            _ => false,
        };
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
        "capital.refinancing",
        &capital.refinancing,
    );

    let mut trap_signals: Vec<String> = Vec::new();
    let mut hard_trap_gate = false;
    for flag in empirical_flags {
        match flag.as_str() {
            "sloan_accruals_high"
            | "beneish_m_manipulation_window"
            | "piotroski_weak"
            | "high_sbc_burn"
            | "shrine_dilution"
            | "ar_outpacing_revenue"
            | "inventory_outpacing_revenue"
            | "valuation_cheap_falling_estimates" => {
                hard_trap_gate = true;
                trap_signals.push(flag.clone());
            }
            "sloan_accruals_elevated" | "beneish_m_grey_zone" => {
                trap_signals.push(flag.clone());
            }
            _ => {}
        }
    }

    if let Some(sbc) = forensics.sbc_fcf.as_value()
        && sbc.fcf_ttm_usd > 0.0
        && sbc.sbc_adjusted_fcf_ttm_usd <= 0.0
    {
        hard_trap_gate = true;
        trap_signals.push("sbc_turns_positive_fcf_negative".to_string());
    }

    if let Some(refi) = capital.refinancing.as_value()
        && refi.tier == "stressed"
    {
        hard_trap_gate = true;
        trap_signals.push("refinancing_stressed".to_string());
    }

    let mut kw_set: BTreeSet<String> = BTreeSet::new();
    let mut max_churn: Option<f64> = None;
    let mut high_risk_churn = false;
    for d in filing_text_diffs {
        if let Some(churn) = d.jaccard_churn.filter(|v| v.is_finite()) {
            max_churn = Some(max_churn.map_or(churn, |cur| cur.max(churn)));
            if matches!(d.item_code.as_str(), "risk_factors" | "critical_accounting")
                && churn >= 0.35
            {
                high_risk_churn = true;
            }
        }
        if let Some(raw_kw) = d.risk_keywords.as_deref() {
            for kw in raw_kw
                .split([',', ';'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                kw_set.insert(kw.to_string());
            }
        }
    }
    let filing_diff_risk_keywords: Vec<String> = kw_set.into_iter().collect();
    if !filing_diff_risk_keywords.is_empty() {
        hard_trap_gate = true;
        trap_signals.push("filing_diff_risk_keywords".to_string());
    }
    if high_risk_churn {
        trap_signals.push("filing_high_risk_churn".to_string());
    }

    ForensicSummary {
        archetype_tags,
        suppressed_metrics,
        value_trap_signals: trap_signals,
        value_trap_gate_active: hard_trap_gate,
        filing_diff_risk_keywords,
        max_filing_jaccard_churn: max_churn.map(round2),
        operating_lease_pct_debt,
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

fn compute_equity_divergence_context(empirical_flags: &[String]) -> EquityDivergenceContext {
    let mut ctx = EquityDivergenceContext::default();
    for flag in empirical_flags {
        match flag.as_str() {
            "wiki_attention_spike"
            | "news_volume_spike"
            | "news_narrative_spike_no_catalyst"
            | "retail_chatter_spike" => ctx.crowd_attention_flags.push(flag.clone()),
            "finra_short_top_decile"
            | "finra_short_bottom_decile"
            | "insider_cluster_buying"
            | "insider_heavy_selling"
            | "insider_exercise_financed_selling"
            | "odds_sharp_move" => ctx.positioning_flags.push(flag.clone()),
            "analyst_crowded_buy"
            | "analyst_crowded_sell_or_hold"
            | "valuation_pe_bottom_quintile_5y"
            | "valuation_pe_top_quintile_5y"
            | "valuation_pb_bottom_quintile_5y"
            | "valuation_pb_top_quintile_5y"
            | "valuation_ev_ebitda_bottom_quintile_5y"
            | "valuation_ev_ebitda_top_quintile_5y"
            | "valuation_dislocation_positive_revisions"
            | "valuation_cheap_falling_estimates"
            | "valuation_rich_falling_estimates" => {
                ctx.valuation_consensus_flags.push(flag.clone())
            }
            "sloan_accruals_high"
            | "sloan_accruals_elevated"
            | "beneish_m_manipulation_window"
            | "beneish_m_grey_zone"
            | "piotroski_weak"
            | "high_sbc_burn"
            | "shrine_dilution"
            | "ar_outpacing_revenue"
            | "inventory_outpacing_revenue" => ctx.forensic_trap_flags.push(flag.clone()),
            "compounding_moat" => ctx.quality_moat_flags.push(flag.clone()),
            _ => {}
        }
    }
    ctx
}

fn compute_dossier_completeness(
    st: &ComputedTickerState,
    narrative: &NarrativeDimension,
    errors: &[SourceErrorRecord],
    finnhub_configured: bool,
    fred_configured: bool,
) -> DossierCompleteness {
    let mut ok_dimensions = Vec::new();
    let mut degraded_dimensions = Vec::new();
    let mut ok_with_caveats = Vec::new();

    struct DimensionEntry<'a> {
        dim: &'a str,
        status: MetricStatus,
        reason: Option<&'a str>,
        as_of: Option<&'a str>,
        conf_flag: Option<&'a str>,
    }

    let entries = [
        DimensionEntry {
            dim: "quote",
            status: st.quote.status,
            reason: st.quote.reason.as_deref(),
            as_of: st.quote.as_of.as_deref(),
            conf_flag: None,
        },
        DimensionEntry {
            dim: "valuation",
            status: st.valuation.status,
            reason: st.valuation.reason.as_deref(),
            as_of: st.valuation.as_of.as_deref(),
            conf_flag: st.valuation.confidence_flag.as_deref(),
        },
        DimensionEntry {
            dim: "analyst_ratings",
            status: st.analyst_ratings.status,
            reason: st.analyst_ratings.reason.as_deref(),
            as_of: st.analyst_ratings.as_of.as_deref(),
            conf_flag: None,
        },
        DimensionEntry {
            dim: "eps_revisions",
            status: st.eps_revisions.status,
            reason: st.eps_revisions.reason.as_deref(),
            as_of: st.eps_revisions.as_of.as_deref(),
            conf_flag: None,
        },
        DimensionEntry {
            dim: "earnings",
            status: st.earnings.status,
            reason: st.earnings.reason.as_deref(),
            as_of: st.earnings.as_of.as_deref(),
            conf_flag: None,
        },
        DimensionEntry {
            dim: "sec_fundamentals",
            status: st.sec_fundamentals.status,
            reason: st.sec_fundamentals.reason.as_deref(),
            as_of: st.sec_fundamentals.as_of.as_deref(),
            conf_flag: None,
        },
        DimensionEntry {
            dim: "recent_filings",
            status: st.recent_filings.status,
            reason: st.recent_filings.reason.as_deref(),
            as_of: st.recent_filings.as_of.as_deref(),
            conf_flag: None,
        },
        DimensionEntry {
            dim: "wikipedia",
            status: st.wiki.status,
            reason: st.wiki.reason.as_deref(),
            as_of: st.wiki.as_of.as_deref(),
            conf_flag: None,
        },
        DimensionEntry {
            dim: "news_velocity",
            status: st.news_velocity.status,
            reason: st.news_velocity.reason.as_deref(),
            as_of: st.news_velocity.as_of.as_deref(),
            conf_flag: st.news_velocity.confidence_flag.as_deref(),
        },
        DimensionEntry {
            dim: "retail_chatter",
            status: st.retail_chatter.status,
            reason: st.retail_chatter.reason.as_deref(),
            as_of: st.retail_chatter.as_of.as_deref(),
            conf_flag: None,
        },
        DimensionEntry {
            dim: "narrative",
            status: narrative.status,
            reason: narrative.reason.as_deref(),
            as_of: narrative.as_of.as_deref(),
            conf_flag: None,
        },
        DimensionEntry {
            dim: "insiders",
            status: st.insiders.status,
            reason: st.insiders.reason.as_deref(),
            as_of: st.insiders.as_of.as_deref(),
            conf_flag: st.insiders.confidence_flag.as_deref(),
        },
        DimensionEntry {
            dim: "short_volume",
            status: st.short_volume.status,
            reason: st.short_volume.reason.as_deref(),
            as_of: st.short_volume.as_of.as_deref(),
            conf_flag: None,
        },
        DimensionEntry {
            dim: "prediction_markets",
            status: st.prediction_markets.status,
            reason: st.prediction_markets.reason.as_deref(),
            as_of: st.prediction_markets.as_of.as_deref(),
            conf_flag: None,
        },
    ];

    for DimensionEntry {
        dim,
        status,
        reason,
        as_of,
        conf_flag,
    } in entries
    {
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

    let mut cap_reasons = Vec::new();
    let mut low = false;
    if matches!(
        st.valuation.status,
        MetricStatus::Missing | MetricStatus::Suspect
    ) {
        low = true;
        cap_reasons.push(format!(
            "valuation is {}",
            metric_status_str(st.valuation.status)
        ));
    }
    if st.sec_fundamentals.status == MetricStatus::Missing {
        low = true;
        cap_reasons.push("sec_fundamentals is missing".to_string());
    }
    if st.insiders.status == MetricStatus::Missing
        && st.short_volume.status == MetricStatus::Missing
    {
        low = true;
        cap_reasons
            .push("both insiders and short_volume positioning feeds are missing".to_string());
    }
    if errors.len() >= 3 {
        low = true;
        cap_reasons.push(format!("{} upstream source errors", errors.len()));
    }

    let mut moderate = false;
    if !low {
        for (dim, status) in [
            ("valuation", st.valuation.status),
            ("quote", st.quote.status),
            ("analyst_ratings", st.analyst_ratings.status),
            ("insiders", st.insiders.status),
            ("short_volume", st.short_volume.status),
            ("news_velocity", st.news_velocity.status),
            ("wikipedia", st.wiki.status),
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
        if !finnhub_configured {
            moderate = true;
            cap_reasons.push("FINNHUB_API_KEY not configured".to_string());
        }
    }

    let confidence_cap = if low {
        "low"
    } else if moderate {
        "moderate"
    } else {
        "high"
    }
    .to_string();

    DossierCompleteness {
        confidence_cap,
        cap_reasons,
        ok_dimensions,
        degraded_dimensions,
        ok_with_caveats,
        optional_enhancers_inactive,
        source_error_count: errors.len(),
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
            Some(_) | None => self.add_or_update_ticker(&symbol, None).await?,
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
        let Some(current_record) = self.db.get_latest_snapshot(&symbol).await? else {
            return Ok(SnapshotDiffReport {
                symbol,
                since,
                status: SnapshotDiffStatus::NoSnapshots,
                current_snapshot_date: None,
                baseline_snapshot_date: None,
                diff: None,
            });
        };
        let current = TickerSnapshot::from_record(current_record)?;
        let current_date = NaiveDate::parse_from_str(&current.snapshot_date, "%Y-%m-%d")
            .map_err(|_| CvcError::InvalidArg("stored snapshot has an invalid date".to_string()))?;
        let previous_record = match baseline {
            SnapshotSince::Last => {
                self.db
                    .get_previous_snapshot(&symbol, &current.snapshot_date)
                    .await?
            }
            SnapshotSince::Days(days) => {
                if let Some(target_date) = current_date.checked_sub_days(Days::new(days)) {
                    let target = target_date.format("%Y-%m-%d").to_string();
                    self.db.get_snapshot_on_or_before(&symbol, &target).await?
                } else {
                    None
                }
            }
            SnapshotSince::Date(date) if date >= current_date => None,
            SnapshotSince::Date(date) => {
                let target = date.format("%Y-%m-%d").to_string();
                self.db.get_snapshot_on_or_before(&symbol, &target).await?
            }
        };
        let Some(previous_record) = previous_record else {
            return Ok(SnapshotDiffReport {
                symbol,
                since,
                status: SnapshotDiffStatus::NoBaseline,
                current_snapshot_date: Some(current.snapshot_date),
                baseline_snapshot_date: None,
                diff: None,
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
        })
    }

    /// Read-only fundamental forensics reader (DB only, no network): XBRL accounting
    /// forensics, reverse-DCF expectations, capital deployment, and filing text diffs.
    pub async fn get_fundamental_forensics(&self, raw_symbol: &str) -> Result<FundamentalContext> {
        let symbol = normalize_symbol(raw_symbol)?;
        let ticker = self.db.get_ticker(&symbol).await?.ok_or_else(|| {
            CvcError::InvalidArg(format!(
                "unknown ticker '{symbol}'; add it to the watchlist first"
            ))
        })?;
        let q_rows = self.db.get_sec_xbrl_quarters(&ticker.symbol, 32).await?;
        let quote_rec = self.db.get_market_quote(&ticker.symbol).await?;
        let val_cache = self.db.get_company_valuation(&ticker.symbol).await?;
        let issuer_class = self
            .db
            .get_issuer_class(&ticker.symbol)
            .await?
            .and_then(|label| IssuerClass::from_label(&label))
            .unwrap_or_default();
        let valuation = compute_valuation_stats_for_issuer(
            quote_rec.as_ref(),
            val_cache.as_ref(),
            &q_rows,
            issuer_class,
        );
        let (hy_oas_pct, ig_oas_pct) = self.latest_credit_spreads().await?;
        let (forensics, expectations, capital) = compute_fundamental_stats(
            valuation.market_cap_usd,
            quote_rec.as_ref(),
            &q_rows,
            issuer_class,
            ticker.cik.as_deref(),
            hy_oas_pct,
            ig_oas_pct,
        );
        let diff_rows = self.db.list_filing_text_diffs(&ticker.symbol, 6).await?;
        let filing_text_diffs = build_filing_diff_summaries(diff_rows);
        let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
            valuation: Some(&valuation),
            forensics: Some(&forensics),
            ..Default::default()
        });
        let forensic_summary = compute_forensic_summary(ForensicSummaryInput {
            issuer_class,
            valuation: &valuation,
            forensics: &forensics,
            expectations: &expectations,
            capital: &capital,
            xbrl_rows: &q_rows,
            empirical_flags: &flags,
            filing_text_diffs: &filing_text_diffs,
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

    /// Latest cached FRED credit spreads feeding refinancing stress tiers (guarded to <=21d fresh).
    async fn latest_credit_spreads(&self) -> Result<(Option<f64>, Option<f64>)> {
        let today = Utc::now().date_naive();
        let since = (today - Duration::days(21)).format("%Y-%m-%d").to_string();
        let latest = |rows: Vec<crate::db::repo::MacroSeriesObservationRecord>| {
            rows.last().map(|r| r.value).filter(|v| v.is_finite())
        };
        let hy = self
            .db
            .get_macro_series_observations("BAMLH0A0HYM2", &since)
            .await
            .map_or(None, latest);
        let ig = self
            .db
            .get_macro_series_observations("BAMLC0A0CM", &since)
            .await
            .map_or(None, latest);
        Ok((hy, ig))
    }

    pub async fn get_watchlist_diff(&self, since: Option<&str>) -> Result<Vec<SnapshotDiffReport>> {
        parse_snapshot_since(since)?;
        let tickers = self.list_watchlist().await?;
        let mut reports = Vec::with_capacity(tickers.len());
        for ticker in tickers {
            reports.push(self.get_ticker_diff(&ticker.symbol, since).await?);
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

    pub async fn scan_watchlist(
        &self,
        sort_by: &str,
        limit: usize,
    ) -> Result<Vec<WatchlistScanRow>> {
        let tickers = self.list_watchlist().await?;
        let mut rows = Vec::with_capacity(tickers.len());
        let mut scratch_errors = Vec::new();
        let shared = self.load_shared_ticker_state().await?;

        for t in tickers {
            let st = self
                .compute_cached_ticker_state(&t, false, false, &mut scratch_errors, Some(&shared))
                .await?;
            let insider_data_available = st.insiders.status != MetricStatus::Missing;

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

    async fn load_apewisdom_sync_state(&self, since_date: &str) -> Result<(Vec<String>, bool)> {
        let dates = self
            .db
            .get_retail_chatter_sync_dates("apewisdom", since_date)
            .await?;
        let today = Utc::now().format("%Y-%m-%d").to_string();
        let synced = !dates.is_empty()
            || self
                .db
                .cache_get(&format!("apewisdom:all-stocks:{today}:p1"), false)
                .await
                .ok()
                .flatten()
                .is_some();
        Ok((dates, synced))
    }

    async fn compute_cached_ticker_state(
        &self,
        ticker: &TickerRecord,
        refresh_links: bool,
        force_refresh_links: bool,
        errors: &mut Vec<SourceErrorRecord>,
        shared: Option<&SharedTickerState>,
    ) -> Result<ComputedTickerState> {
        let since_date = (Utc::now() - Duration::days(95))
            .format("%Y-%m-%d")
            .to_string();
        let daily = self
            .db
            .get_daily_metrics(&ticker.symbol, &since_date)
            .await?;

        let now_ts = Utc::now().timestamp();
        let since_90d_ts = now_ts - 90 * 86_400;

        let mut wiki = compute_wiki_stats(
            &daily,
            ticker.wiki_slug.clone(),
            &ticker.symbol,
            &ticker.name,
        );
        let wiki_audit = self.db.get_wiki_spike_audit(&ticker.symbol).await?;
        let short_volume = compute_finra_short_stats(&daily);

        let insider_since_date = (Utc::now() - Duration::days(90))
            .format("%Y-%m-%d")
            .to_string();
        let txs = self
            .db
            .get_insider_transactions(&ticker.symbol, &insider_since_date)
            .await?;
        let mut insiders =
            compute_insider_stats(&txs, ticker.cik.is_some(), short_volume.sample_days);
        let meta = self.db.get_insider_sync_meta(&ticker.symbol).await?;
        apply_insider_sync_meta(&mut insiders, meta.as_ref());

        let links = self.db.list_event_links(&ticker.symbol).await?;
        let mut linked_market_rows = Vec::new();
        for link in &links {
            let opt = if refresh_links {
                self.refresh_single_link(link, force_refresh_links, errors)
                    .await
            } else {
                self.build_cached_link_stats(link).await
            };
            if let Some(st) = opt {
                linked_market_rows.push(st);
            }
        }
        let prediction_markets = compute_prediction_markets_stats(&linked_market_rows);

        let quote_rec = self.db.get_market_quote(&ticker.symbol).await?;
        let quote = compute_quote_stats(quote_rec.as_ref());

        let recs = self
            .db
            .get_analyst_recommendations(&ticker.symbol, 6)
            .await?;
        let analyst_ratings = compute_analyst_rating_stats(&recs);

        let earn_rows = self.db.get_earnings_records(&ticker.symbol).await?;
        let earnings = compute_earnings_stats(&earn_rows);

        let target_period = earnings
            .upcoming
            .as_ref()
            .map(|u| match (u.year, u.quarter) {
                (Some(y), Some(q)) => format!("{y}Q{q}"),
                _ => u.date.clone(),
            });
        let snaps = if let Some(tp) = target_period.as_deref() {
            self.db
                .get_eps_estimate_snapshots(&ticker.symbol, tp)
                .await
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let eps_revisions = compute_eps_revision_stats(&snaps, target_period.as_deref());

        let q_rows = self.db.get_sec_xbrl_quarters(&ticker.symbol, 32).await?;
        let val_cache = self.db.get_company_valuation(&ticker.symbol).await?;
        let sec_fundamentals = compute_sec_fundamentals_stats(&q_rows);
        let issuer_class = self
            .db
            .get_issuer_class(&ticker.symbol)
            .await?
            .and_then(|label| IssuerClass::from_label(&label))
            .unwrap_or_default();
        let valuation = compute_valuation_stats_for_issuer(
            quote_rec.as_ref(),
            val_cache.as_ref(),
            &q_rows,
            issuer_class,
        );
        let (hy_oas_pct, ig_oas_pct) = self.latest_credit_spreads().await?;
        let (forensics, expectations, capital) = compute_fundamental_stats(
            valuation.market_cap_usd,
            quote_rec.as_ref(),
            &q_rows,
            issuer_class,
            ticker.cik.as_deref(),
            hy_oas_pct,
            ig_oas_pct,
        );

        let raw_filings = self
            .db
            .get_recent_text_evidence(&ticker.symbol, &["sec_filing"], 8)
            .await?;
        let filing_dates_items: Vec<(String, String)> = raw_filings
            .iter()
            .filter_map(|r| {
                let d = DateTime::from_timestamp(r.published_at, 0)?
                    .format("%Y-%m-%d")
                    .to_string();
                Some((d, r.title_or_text.clone()))
            })
            .collect();
        let recent_filings = build_recent_filings_stats(raw_filings);

        let raw_finnhub_news = self
            .db
            .get_text_evidence_since(&ticker.symbol, &["finnhub"], since_90d_ts, 3000)
            .await?;
        let rss_sources = self.config.rss_news_sources();
        let (raw_vel_rows, vel_source) = if raw_finnhub_news.is_empty() {
            (
                self.db
                    .get_text_evidence_since(&ticker.symbol, rss_sources, since_90d_ts, 1000)
                    .await?,
                "rss_local",
            )
        } else {
            (raw_finnhub_news, "finnhub")
        };
        let vel_rows: Vec<TextEvidenceRecord> = raw_vel_rows
            .into_iter()
            .filter(|r| {
                headline_matches_ticker(&r.title_or_text, &ticker.symbol, Some(&ticker.name))
            })
            .collect();
        let news_velocity = compute_news_velocity_stats(
            &vel_rows,
            vel_source,
            &ticker.symbol,
            &ticker.name,
            &filing_dates_items,
            now_ts,
            Some(ticker.added_at),
        );

        let chatter_rows = self
            .db
            .get_retail_chatter_daily(&ticker.symbol, &since_date)
            .await?;
        let (chatter_sync_dates, ape_synced) = if let Some(shared) = shared {
            (shared.chatter_sync_dates.clone(), shared.ape_synced)
        } else {
            self.load_apewisdom_sync_state(&since_date).await?
        };
        let retail_chatter =
            compute_retail_chatter_stats(&chatter_rows, &chatter_sync_dates, ape_synced);

        let upcoming_earnings_date = earnings.upcoming.as_ref().map(|u| u.date.as_str());
        let has_fin_comove = detect_financial_co_movement(
            &daily,
            quote_rec.as_ref(),
            &news_velocity,
            &filing_dates_items,
            upcoming_earnings_date,
            wiki.as_of.as_deref(),
        );
        apply_wiki_spike_filter(&mut wiki, wiki_audit.as_ref(), has_fin_comove);

        let today_str = Utc::now().date_naive().format("%Y-%m-%d").to_string();
        let insider_flag_reference = daily
            .last()
            .map(|row| row.trade_date.clone())
            .map(|d| if d > today_str { d } else { today_str.clone() })
            .or(Some(today_str));
        let empirical_flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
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
            as_of: insider_flag_reference.as_deref(),
        });

        Ok(ComputedTickerState {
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
            earnings,
            sec_fundamentals,
            recent_filings,
            issuer_class,
            forensics,
            expectations,
            capital,
            empirical_flags,
        })
    }

    async fn capture_ticker_snapshot(
        &self,
        ticker: &TickerRecord,
        state: &ComputedTickerState,
        captured_at: &str,
    ) -> Result<Option<SnapshotDiff>> {
        let snapshot_date = captured_at.get(..10).unwrap_or(captured_at).to_string();
        let current = TickerSnapshot::new(
            ticker.symbol.clone(),
            snapshot_date,
            captured_at.to_string(),
            state.empirical_flags.iter().cloned().collect(),
            build_snapshot_metrics(state),
        );
        let previous = self
            .db
            .get_previous_snapshot(&ticker.symbol, &current.snapshot_date)
            .await?
            .map(TickerSnapshot::from_record)
            .transpose()?;
        let diff = previous
            .as_ref()
            .map(|previous| diff_snapshots(previous, &current));
        self.db.upsert_snapshot(&current.to_record()).await?;
        Ok(diff)
    }

    pub(super) async fn load_shared_ticker_state(&self) -> Result<SharedTickerState> {
        let since_date = (Utc::now() - Duration::days(95))
            .format("%Y-%m-%d")
            .to_string();
        let (chatter_sync_dates, ape_synced) = self.load_apewisdom_sync_state(&since_date).await?;
        Ok(SharedTickerState {
            chatter_sync_dates,
            ape_synced,
        })
    }

    pub(super) async fn capture_synced_ticker_snapshot(
        &self,
        ticker: &TickerRecord,
        refresh_links: bool,
        errors: &mut Vec<SourceErrorRecord>,
        shared: Option<&SharedTickerState>,
    ) -> Result<()> {
        let as_of_utc = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let state = self
            .compute_cached_ticker_state(ticker, refresh_links, false, errors, shared)
            .await?;
        self.capture_ticker_snapshot(ticker, &state, &as_of_utc)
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
        let st = self
            .compute_cached_ticker_state(
                ticker,
                refresh_links,
                force_refresh_links,
                &mut errors,
                None,
            )
            .await?;
        let changes_since_last_scan = self
            .capture_ticker_snapshot(ticker, &st, &as_of_utc)
            .await?;

        // Dimension 2 (metadata) + Untrusted Text block (placed last)
        let news_sources = self.config.all_news_sources();
        let raw_headlines: Vec<TextEvidenceRecord> = self
            .db
            .get_recent_text_evidence(&ticker.symbol, news_sources, 48)
            .await?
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

        let diff_rows = self.db.list_filing_text_diffs(&ticker.symbol, 6).await?;
        let filing_text_diffs = build_filing_diff_summaries(diff_rows);
        let q_rows = self.db.get_sec_xbrl_quarters(&ticker.symbol, 4).await?;
        let forensic_summary = compute_forensic_summary(ForensicSummaryInput {
            issuer_class: st.issuer_class,
            valuation: &st.valuation,
            forensics: &st.forensics,
            expectations: &st.expectations,
            capital: &st.capital,
            xbrl_rows: &q_rows,
            empirical_flags: &st.empirical_flags,
            filing_text_diffs: &filing_text_diffs,
        });
        let data_completeness = compute_dossier_completeness(
            &st,
            &narrative,
            &errors,
            self.config.finnhub_api_key.is_some(),
            self.config.fred_api_key.is_some(),
        );
        let divergence_context = compute_equity_divergence_context(&st.empirical_flags);
        let fundamental_context = FundamentalContext {
            issuer_class: st.issuer_class,
            forensics: st.forensics,
            expectations: st.expectations,
            capital: st.capital,
            filing_text_diffs,
            forensic_summary,
        };

        Ok(TickerDossier {
            schema: TICKER_DOSSIER_SCHEMA.to_string(),
            symbol: ticker.symbol.clone(),
            name: ticker.name.clone(),
            cik: ticker.cik.clone(),
            as_of_utc,
            empirical_flags: st.empirical_flags,
            data_completeness,
            divergence_context,
            changes_since_last_scan,
            attention: AttentionDimension {
                wikipedia: st.wiki,
                news_velocity: st.news_velocity,
                retail_chatter: st.retail_chatter,
            },
            narrative,
            insiders: st.insiders,
            short_volume: st.short_volume,
            prediction_markets: st.prediction_markets,
            market_context: MarketContext {
                quote: st.quote,
                valuation: st.valuation,
                analyst_ratings: st.analyst_ratings,
                eps_revisions: st.eps_revisions,
                earnings: st.earnings,
                sec_fundamentals: st.sec_fundamentals,
                recent_filings: st.recent_filings,
            },
            fundamental_context,
            source_errors: errors,
            untrusted_text,
        })
    }
}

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
        attention_z_score: state.wiki.log_mad_z,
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
        let cleaned = clean_snippet(&record.title_or_text, 220);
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
