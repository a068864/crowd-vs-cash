#![expect(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "integration test fixtures and scenario assertions exceed production line budget"
)]

use std::collections::BTreeMap;

use chrono::{Duration, Months, NaiveDate, TimeZone, Utc};
use crowd_vs_cash::config::AppConfig;
use crowd_vs_cash::db::repo::{
    AnalystRecommendationRecord, CftcCotRecord, CompanyValuationRecord, DailyMetricRow,
    EarningsRecord, EpsEstimateSnapshotRecord, InsiderSyncMetaRecord, InsiderTxRecord, LinkBasis,
    MarketQuoteRecord, SecXbrlQuarterRecord, TextEvidenceRecord, TickerMetadata, TickerRecord,
};
use crowd_vs_cash::service::{
    CvcService, SnapshotMetrics, TICKER_DOSSIER_SCHEMA, TickerDossier, TickerSnapshot,
    build_untrusted_text_table,
};
use crowd_vs_cash::sources::{SourceClients, apewisdom, edgar, finnhub, finra, wikipedia};
use crowd_vs_cash::stats::{
    ANNUAL_REPORT_SECTIONS, ContrarianConvictionTier, ContrarianRegime, DiffSeverity,
    EmpiricalFlagInputs, EpsRevisionStats, FilingDiffGateInput, FilingText, ForensicTrigger,
    ForensicsStats, InsiderStats, LinkedMarketStats, MarketQuoteStats, MetricMoveKind,
    MetricStatus, MetricValue, QUARTERLY_REPORT_SECTIONS, RegimeThresholds, RetailChatterStats,
    SnapshotDiffStatus, ValuationStats, WikiSpikeContext, WikiStats, apply_insider_sync_meta,
    apply_wiki_spike_filter, classify_contrarian_regime, classify_headline_event_type,
    compute_analyst_rating_stats, compute_cftc_cot_stats, compute_earnings_stats,
    compute_eps_revision_stats, compute_filing_text_diffs, compute_finra_short_stats,
    compute_insider_stats, compute_news_velocity_stats, compute_prediction_markets_stats,
    compute_retail_chatter_stats, compute_valuation_stats, compute_wiki_stats,
    detect_modal_hardening, diff_snapshots, empirical_percentile, evaluate_empirical_flags,
    evaluate_forensic_gate, median, poisson_upper_tail, rolling_dated_means, round2, round4,
    strip_date_rollforwards, verify_wiki_slug,
};

mod common;

fn synthetic_daily_rows(days: usize) -> Vec<DailyMetricRow> {
    let end = NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
    (0..days)
        .map(|i| {
            let is_tail = i >= days.saturating_sub(7);
            DailyMetricRow {
                symbol: "NVDA".to_string(),
                trade_date: (end - Duration::days((days - 1 - i) as i64))
                    .format("%Y-%m-%d")
                    .to_string(),
                wiki_views: Some(if is_tail {
                    90_000
                } else {
                    20_000 + (i as i64 * 100)
                }),
                finra_short_vol: Some(if i >= days.saturating_sub(10) {
                    680_000.0
                } else {
                    420_000.0
                }),
                finra_total_vol: Some(1_000_000.0),
                finra_short_ratio: Some(if i >= days.saturating_sub(10) {
                    0.68
                } else {
                    0.42 + (i as f64 * 0.001)
                }),
                updated_at: 1_796_000_000,
            }
        })
        .collect()
}

fn xbrl_row(period_end: &str, fiscal_period: &str) -> SecXbrlQuarterRecord {
    SecXbrlQuarterRecord {
        symbol: "TEST".into(),
        period_end: period_end.into(),
        fiscal_period: fiscal_period.into(),
        form: if fiscal_period == "FY" {
            "10-K"
        } else {
            "10-Q"
        }
        .into(),
        revenue_usd: None,
        eps_diluted: None,
        operating_income_usd: None,
        da_usd: None,
        net_income_usd: None,
        ocf_usd: None,
        capex_usd: None,
        buybacks_usd: None,
        cash_st_inv_usd: None,
        total_debt_usd: None,
        equity_usd: None,
        diluted_shares: None,
        currency: Some("USD".into()),
        filed_date: None,
        updated_at: 0,
        ..Default::default()
    }
}

#[test]
fn empirical_percentiles_and_flags_work_without_composite_weights() {
    assert_eq!(median(&[10.0, 2.0, 30.0]), Some(10.0));
    assert_eq!(median(&[10.0, 20.0, 30.0, 40.0]), Some(25.0));

    let pct = empirical_percentile(&[1.0, 2.0, 3.0, 4.0, 5.0], 5.0).unwrap();
    assert!((pct - 90.0).abs() < 1e-6);

    let rows = synthetic_daily_rows(60);
    let wiki = compute_wiki_stats(&rows, Some("Nvidia".into()), "NVDA", "Nvidia");
    assert_eq!(wiki.status, MetricStatus::Ok);
    assert!(wiki.slug_verified);
    assert!(wiki.percentile_90d.unwrap() >= 90.0);
    assert!(wiki.ratio_7d_to_90d_median.unwrap() > 3.0);

    let finra = compute_finra_short_stats(&rows);
    assert_eq!(finra.status, MetricStatus::Ok);
    assert!(finra.percentile_90d.unwrap() >= 90.0);
    assert!((finra.avg_10d_short_pct.unwrap() - 68.0).abs() < 0.01);
    assert!((finra.latest_short_pct.unwrap() - 68.0).abs() < 0.01);

    let txs = vec![
        InsiderTxRecord {
            accession_no: "a1".into(),
            line_idx: 0,
            symbol: "NVDA".into(),
            filing_date: "2026-11-10".into(),
            trade_date: "2026-11-09".into(),
            insider_name: "CEO ONE".into(),
            insider_title: "CEO".into(),
            tx_code: "P".into(),
            shares: 1000.0,
            price: 100.0,
            usd_value: 100_000.0,
            is_10b5_1: false,
            is_corporate_insider: true,
            is_ten_pct_owner: false,
            ownership_type: "D".into(),
            nature_of_ownership: None,
            post_tx_shares: Some(11_000.0),
            rpt_owner_cik: None,
            is_amendment: false,
            pre_tx_shares: None,
            is_plan_flagged: false,
            is_footnote_10b5_1: false,
            is_tax_withholding: false,
            ..Default::default()
        },
        InsiderTxRecord {
            accession_no: "a2".into(),
            line_idx: 0,
            symbol: "NVDA".into(),
            filing_date: "2026-11-12".into(),
            trade_date: "2026-11-11".into(),
            insider_name: "CFO TWO".into(),
            insider_title: "CFO".into(),
            tx_code: "P".into(),
            shares: 2000.0,
            price: 100.0,
            usd_value: 200_000.0,
            is_10b5_1: false,
            is_corporate_insider: true,
            is_ten_pct_owner: false,
            ownership_type: "D".into(),
            nature_of_ownership: None,
            post_tx_shares: Some(12_000.0),
            rpt_owner_cik: None,
            is_amendment: false,
            pre_tx_shares: None,
            is_plan_flagged: false,
            is_footnote_10b5_1: false,
            is_tax_withholding: false,
            ..Default::default()
        },
    ];
    let insiders = compute_insider_stats(&txs, true, finra.sample_days);
    assert_eq!(insiders.status, MetricStatus::Ok);
    assert_eq!(insiders.discretionary_buys.distinct_insiders, 2);
    assert_eq!(insiders.discretionary_buys.cluster_count_14d, 1);
    assert_eq!(insiders.discretionary_buys.total_usd, 300_000.0);

    let markets = vec![LinkedMarketStats {
        venue: "kalshi".into(),
        external_id: "KXTEST".into(),
        title: "Test Contract".into(),
        relation: "bullish".into(),
        yes_prob_pct: Some(65.0),
        delta_24h_pp: Some(3.0),
        delta_7d_pp: Some(14.0),
        delta_14d_pp: Some(18.0),
        volume_usd: Some(50_000.0),
        spread_pp: Some(2.0),
        link_basis: LinkBasis::DirectSettlement,
        liquidity_usd: None,
        open_interest_usd: None,
        thin_or_context_only: false,
        as_of_utc: Some("2026-12-04T08:00:00Z".into()),
        url: Some("https://kalshi.com/markets/kxtest".into()),
    }];
    let pm = compute_prediction_markets_stats(&markets);
    assert_eq!(pm.status, MetricStatus::Ok);
    assert_eq!(pm.max_abs_delta_7d_pp, Some(14.0));
    let contracts = pm.contracts.as_ref().unwrap();
    assert_eq!(contracts.columns.last().map(String::as_str), Some("url"));
    assert_eq!(
        contracts.rows[0].last().and_then(|value| value.as_str()),
        Some("https://kalshi.com/markets/kxtest")
    );

    let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        wiki: Some(&wiki),
        finra: Some(&finra),
        insiders: Some(&insiders),
        prediction_markets: Some(&pm),
        ..EmpiricalFlagInputs::default()
    });
    assert!(flags.contains(&"wiki_attention_spike".to_string()));
    assert!(flags.contains(&"finra_short_top_decile".to_string()));
    assert!(flags.contains(&"insider_cluster_buying".to_string()));
    assert!(flags.contains(&"odds_sharp_move".to_string()));
}

#[test]
fn prediction_markets_require_known_liquidity_and_spread_for_moves() {
    let market = |volume, spread, delta| LinkedMarketStats {
        venue: "kalshi".into(),
        external_id: "KXTEST".into(),
        title: "Test".into(),
        relation: "macro".into(),
        yes_prob_pct: Some(50.0),
        delta_24h_pp: None,
        delta_7d_pp: delta,
        delta_14d_pp: None,
        volume_usd: volume,
        spread_pp: spread,
        link_basis: LinkBasis::MacroProxy,
        liquidity_usd: None,
        open_interest_usd: None,
        thin_or_context_only: false,
        as_of_utc: None,
        url: None,
    };

    let boundary =
        compute_prediction_markets_stats(&[market(Some(10_000.0), Some(10.0), Some(12.0))]);
    assert_eq!(boundary.status, MetricStatus::Ok);
    assert_eq!(boundary.max_abs_delta_7d_pp, Some(12.0));

    for missing in [
        market(None, Some(2.0), Some(12.0)),
        market(Some(20_000.0), None, Some(12.0)),
    ] {
        let stats = compute_prediction_markets_stats(&[missing]);
        assert_eq!(stats.status, MetricStatus::Thin);
        assert_eq!(stats.max_abs_delta_7d_pp, None);
    }

    let mixed = compute_prediction_markets_stats(&[
        market(Some(20_000.0), Some(2.0), Some(3.0)),
        market(None, None, Some(25.0)),
    ]);
    assert_eq!(mixed.status, MetricStatus::Ok);
    assert_eq!(mixed.max_abs_delta_7d_pp, Some(3.0));
    let wiki_empty = compute_wiki_stats(&[], None, "X", "X");
    let finra_empty = compute_finra_short_stats(&[]);
    let insiders_empty = compute_insider_stats(&[], true, 0);
    let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        wiki: Some(&wiki_empty),
        finra: Some(&finra_empty),
        insiders: Some(&insiders_empty),
        prediction_markets: Some(&mixed),
        ..EmpiricalFlagInputs::default()
    });
    assert!(!flags.contains(&"odds_sharp_move".to_string()));
}

#[test]
fn thin_history_recent_ipo_nulls_percentiles_and_marks_suspect_slug_and_ipo_sells() {
    let mut small_rows = synthetic_daily_rows(10);
    // Simulate legal-entity redirect slug with near-zero Wikipedia views
    for r in &mut small_rows {
        r.symbol = "ANT".to_string();
        r.wiki_views = Some(0);
    }
    small_rows[9].wiki_views = Some(1);

    let wiki = compute_wiki_stats(
        &small_rows,
        Some("Anthropic,_PBC".into()),
        "ANT",
        "Anthropic, Pbc",
    );
    assert_eq!(wiki.status, MetricStatus::Suspect);
    assert!(!wiki.slug_verified);
    assert!(
        wiki.percentile_90d.is_none(),
        "suspect wiki must null percentile"
    );
    assert!(wiki.reason.is_some());

    // Valid slug with <30 days must be Thin with null percentile
    let valid_thin_rows = synthetic_daily_rows(15);
    let wiki_thin = compute_wiki_stats(&valid_thin_rows, Some("Nvidia".into()), "NVDA", "Nvidia");
    assert_eq!(wiki_thin.status, MetricStatus::Thin);
    assert!(wiki_thin.slug_verified);
    assert!(wiki_thin.percentile_90d.is_none());

    let finra = compute_finra_short_stats(&small_rows);
    assert_eq!(finra.status, MetricStatus::Thin);
    assert!(
        finra.percentile_90d.is_none(),
        "thin FINRA must null percentile"
    );

    // Percent-encoded slug (like AT%26T) must also fail slug_verified
    let encoded_wiki = compute_wiki_stats(&valid_thin_rows, Some("AT%26T".into()), "T", "AT&T");
    assert_eq!(encoded_wiki.status, MetricStatus::Suspect);
    assert!(!encoded_wiki.slug_verified);
    assert!(encoded_wiki.percentile_90d.is_none());

    // Post-IPO insider sales during thin FINRA window (<20d) -> Suspect, no heavy-selling flag
    let ipo_txs = vec![
        InsiderTxRecord {
            accession_no: "ipo1".into(),
            line_idx: 0,
            symbol: "ANT".into(),
            filing_date: "2026-11-21".into(),
            trade_date: "2026-11-20".into(),
            insider_name: "Founder A".into(),
            insider_title: "CEO".into(),
            tx_code: "S".into(),
            shares: 1_000_000.0,
            price: 83.0,
            usd_value: 83_000_000.0,
            is_10b5_1: false,
            is_corporate_insider: true,
            is_ten_pct_owner: false,
            ownership_type: "D".into(),
            nature_of_ownership: None,
            post_tx_shares: None,
            rpt_owner_cik: None,
            is_amendment: false,
            pre_tx_shares: None,
            is_plan_flagged: false,
            is_footnote_10b5_1: false,
            is_tax_withholding: false,
            ..Default::default()
        },
        InsiderTxRecord {
            accession_no: "ipo2".into(),
            line_idx: 0,
            symbol: "ANT".into(),
            filing_date: "2026-11-21".into(),
            trade_date: "2026-11-20".into(),
            insider_name: "Founder B".into(),
            insider_title: "President".into(),
            tx_code: "S".into(),
            shares: 1_000_000.0,
            price: 83.0,
            usd_value: 83_000_000.0,
            is_10b5_1: false,
            is_corporate_insider: true,
            is_ten_pct_owner: false,
            ownership_type: "D".into(),
            nature_of_ownership: None,
            post_tx_shares: None,
            rpt_owner_cik: None,
            is_amendment: false,
            pre_tx_shares: None,
            is_plan_flagged: false,
            is_footnote_10b5_1: false,
            is_tax_withholding: false,
            ..Default::default()
        },
        InsiderTxRecord {
            accession_no: "ipo3".into(),
            line_idx: 0,
            symbol: "ANT".into(),
            filing_date: "2026-11-28".into(),
            trade_date: "2026-11-27".into(),
            insider_name: "CFO C".into(),
            insider_title: "CFO".into(),
            tx_code: "S".into(),
            shares: 500_000.0,
            price: 90.0,
            usd_value: 45_000_000.0,
            is_10b5_1: false,
            is_corporate_insider: true,
            is_ten_pct_owner: false,
            ownership_type: "D".into(),
            nature_of_ownership: None,
            post_tx_shares: None,
            rpt_owner_cik: None,
            is_amendment: false,
            pre_tx_shares: None,
            is_plan_flagged: false,
            is_footnote_10b5_1: false,
            is_tax_withholding: false,
            ..Default::default()
        },
    ];
    let insiders = compute_insider_stats(&ipo_txs, true, finra.sample_days);
    assert_eq!(insiders.status, MetricStatus::Suspect);
    assert_eq!(insiders.other_sells.distinct_insiders, 3);
    assert_eq!(insiders.other_sells.cluster_count_14d, 1);

    let pm_none = compute_prediction_markets_stats(&[]);
    assert_eq!(pm_none.status, MetricStatus::Missing);
    assert_eq!(pm_none.linked_count, 0);
    assert!(pm_none.contracts.is_none());

    let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        wiki: Some(&wiki),
        finra: Some(&finra),
        insiders: Some(&insiders),
        prediction_markets: Some(&pm_none),
        ..EmpiricalFlagInputs::default()
    });
    assert!(
        flags.is_empty(),
        "flags must not fire on thin/suspect/missing metrics"
    );
}

#[test]
fn insider_buckets_separate_10b5_1_from_discretionary_and_ignore_routine_selling_flag() {
    let txs = vec![
        InsiderTxRecord {
            accession_no: "p1".into(),
            line_idx: 0,
            symbol: "NVDA".into(),
            filing_date: "2026-11-01".into(),
            trade_date: "2026-10-31".into(),
            insider_name: "Exec One".into(),
            insider_title: "CFO".into(),
            tx_code: "S".into(),
            shares: 1000.0,
            price: 150.0,
            usd_value: 150_000.0,
            is_10b5_1: true,
            is_corporate_insider: true,
            is_ten_pct_owner: false,
            ownership_type: "D".into(),
            nature_of_ownership: None,
            post_tx_shares: None,
            rpt_owner_cik: None,
            is_amendment: false,
            pre_tx_shares: None,
            is_plan_flagged: false,
            is_footnote_10b5_1: false,
            is_tax_withholding: false,
            ..Default::default()
        },
        InsiderTxRecord {
            accession_no: "p2".into(),
            line_idx: 0,
            symbol: "NVDA".into(),
            filing_date: "2026-11-05".into(),
            trade_date: "2026-11-04".into(),
            insider_name: "Exec Two".into(),
            insider_title: "GC".into(),
            tx_code: "S".into(),
            shares: 2000.0,
            price: 150.0,
            usd_value: 300_000.0,
            is_10b5_1: true,
            is_corporate_insider: true,
            is_ten_pct_owner: false,
            ownership_type: "D".into(),
            nature_of_ownership: None,
            post_tx_shares: None,
            rpt_owner_cik: None,
            is_amendment: false,
            pre_tx_shares: None,
            is_plan_flagged: false,
            is_footnote_10b5_1: false,
            is_tax_withholding: false,
            ..Default::default()
        },
        InsiderTxRecord {
            accession_no: "p3".into(),
            line_idx: 0,
            symbol: "NVDA".into(),
            filing_date: "2026-11-10".into(),
            trade_date: "2026-11-09".into(),
            insider_name: "Exec Three".into(),
            insider_title: "VP".into(),
            tx_code: "S".into(),
            shares: 3000.0,
            price: 150.0,
            usd_value: 450_000.0,
            is_10b5_1: true,
            is_corporate_insider: true,
            is_ten_pct_owner: false,
            ownership_type: "D".into(),
            nature_of_ownership: None,
            post_tx_shares: None,
            rpt_owner_cik: None,
            is_amendment: false,
            pre_tx_shares: None,
            is_plan_flagged: false,
            is_footnote_10b5_1: false,
            is_tax_withholding: false,
            ..Default::default()
        },
    ];
    let ins = compute_insider_stats(&txs, true, 60);
    assert_eq!(ins.status, MetricStatus::Ok);
    assert_eq!(ins.plan_10b5_1_sells.tx_count, 3);
    assert_eq!(ins.plan_10b5_1_sells.distinct_insiders, 3);
    assert_eq!(ins.plan_10b5_1_sells.cluster_count_14d, 1);
    assert_eq!(ins.other_sells.tx_count, 0);

    let rows = synthetic_daily_rows(5);
    let wiki = compute_wiki_stats(&rows, None, "NVDA", "Nvidia");
    let finra = compute_finra_short_stats(&rows);
    let pm = compute_prediction_markets_stats(&[]);
    let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        wiki: Some(&wiki),
        finra: Some(&finra),
        insiders: Some(&ins),
        prediction_markets: Some(&pm),
        ..EmpiricalFlagInputs::default()
    });
    assert!(
        !flags.contains(&"insider_heavy_selling".to_string()),
        "routine 10b5-1 sales must not fire insider_heavy_selling"
    );
}

#[test]
fn untrusted_text_dedups_strips_html_urls_and_assigns_stable_ids() {
    let items = vec![
        TextEvidenceRecord {
            id: "1".into(),
            symbol: "NVDA".into(),
            source: "finnhub".into(),
            published_at: 1_796_362_000,
            title_or_text:
                "[Yahoo] Nvidia shares slip after <b>AI report</b> https://spam.example/x".into(),
            url: Some("https://finnhub.io/api/news?id=123".into()),
        },
        TextEvidenceRecord {
            id: "2".into(),
            symbol: "NVDA".into(),
            source: "google_news".into(),
            published_at: 1_796_362_000,
            title_or_text: "Nvidia shares slip after AI report - Yahoo Finance".into(),
            url: Some("https://news.google.com/rss/articles/LONG_TRACKING".into()),
        },
        TextEvidenceRecord {
            id: "3".into(),
            symbol: "NVDA".into(),
            source: "yahoo".into(),
            published_at: 1_796_361_000,
            title_or_text: "Distinct semiconductor demand outlook for 2027".into(),
            url: Some("https://finance.yahoo.com/news/2".into()),
        },
    ];
    let (tbl, deduped, latest, sources) = build_untrusted_text_table(items, "H", 10);
    assert_eq!(tbl.columns, vec!["id", "date", "source", "text", "url"]);
    assert_eq!(tbl.rows.len(), 2);
    assert_eq!(deduped, 1);
    assert_eq!(tbl.rows[0][0], "H1");
    assert_eq!(tbl.rows[1][0], "H2");
    let first_text = tbl.rows[0][3].as_str().unwrap();
    assert!(!first_text.contains("<b>"));
    assert!(!first_text.contains("https://"));
    assert_eq!(
        tbl.rows[0][4].as_str(),
        Some("https://finnhub.io/api/news?id=123")
    );
    assert_eq!(
        tbl.rows[1][4].as_str(),
        Some("https://finance.yahoo.com/news/2")
    );
    assert!(latest.is_some());
    assert!(sources.contains("finnhub"));
}

#[test]
fn untrusted_text_borda_older_multi_publisher_cluster_outranks_newer_single_publisher() {
    let items = vec![
        // Brand-new single-publisher cluster (pubs=1, latest=1_796_400_000)
        // rank_publishers=3, rank_recency=1 => borda_score=4
        TextEvidenceRecord {
            id: "new_single".into(),
            symbol: "NVDA".into(),
            source: "yahoo".into(),
            published_at: 1_796_400_000,
            title_or_text: "Nvidia analyst updates price target ahead of conference".into(),
            url: Some("https://finance.yahoo.com/news/price-target".into()),
        },
        // Slightly older 3-publisher cluster (pubs=3, latest=1_796_396_400)
        // rank_publishers=1, rank_recency=2 => borda_score=3 (wins H1)
        TextEvidenceRecord {
            id: "multi_direct".into(),
            symbol: "NVDA".into(),
            source: "finnhub".into(),
            published_at: 1_796_396_000,
            title_or_text: "[Reuters] Nvidia unveils Rubin data center architecture".into(),
            url: Some("https://finnhub.io/api/news?id=rubin-1".into()),
        },
        TextEvidenceRecord {
            id: "multi_g1".into(),
            symbol: "NVDA".into(),
            source: "google_news".into(),
            published_at: 1_796_396_200,
            title_or_text: "Nvidia unveils Rubin data center architecture - Bloomberg".into(),
            url: Some("https://news.google.com/rss/articles/RUBIN_BBG".into()),
        },
        TextEvidenceRecord {
            id: "multi_g2".into(),
            symbol: "NVDA".into(),
            source: "google_news".into(),
            published_at: 1_796_396_400,
            title_or_text: "Nvidia unveils Rubin data center architecture - WSJ".into(),
            url: Some("https://news.google.com/rss/articles/RUBIN_WSJ".into()),
        },
        // Older 2-publisher cluster (pubs=2, latest=1_796_390_100)
        // rank_publishers=2, rank_recency=3 => borda_score=5
        TextEvidenceRecord {
            id: "old_two_a".into(),
            symbol: "NVDA".into(),
            source: "finnhub".into(),
            published_at: 1_796_390_000,
            title_or_text: "[CNBC] Nvidia expands Taiwan packaging capacity for Blackwell".into(),
            url: Some("https://finnhub.io/api/news?id=taiwan-1".into()),
        },
        TextEvidenceRecord {
            id: "old_two_b".into(),
            symbol: "NVDA".into(),
            source: "google_news".into(),
            published_at: 1_796_390_100,
            title_or_text: "Nvidia expands Taiwan packaging capacity for Blackwell - Barrons"
                .into(),
            url: Some("https://news.google.com/rss/articles/TAIWAN_BARRONS".into()),
        },
    ];

    let (tbl, deduped, _, _) = build_untrusted_text_table(items.clone(), "H", 10);
    assert_eq!(tbl.rows.len(), 3);
    assert_eq!(deduped, 3);
    assert_eq!(tbl.rows[0][0], "H1");
    assert_eq!(tbl.rows[1][0], "H2");
    assert_eq!(tbl.rows[2][0], "H3");
    assert_eq!(
        tbl.rows[0][4].as_str(),
        Some("https://finnhub.io/api/news?id=rubin-1"),
        "slightly older 3-publisher cluster must outrank brand-new single-publisher article"
    );
    assert_eq!(
        tbl.rows[1][4].as_str(),
        Some("https://finance.yahoo.com/news/price-target")
    );
    assert_eq!(
        tbl.rows[2][4].as_str(),
        Some("https://finnhub.io/api/news?id=taiwan-1")
    );

    // Input order must not change Borda output.
    let reversed: Vec<TextEvidenceRecord> = items.into_iter().rev().collect();
    let (tbl_rev, deduped_rev, _, _) = build_untrusted_text_table(reversed, "H", 10);
    assert_eq!(tbl_rev.rows, tbl.rows);
    assert_eq!(deduped_rev, deduped);
}

#[test]
fn untrusted_text_borda_tie_breaking_is_deterministic() {
    // Part 1: Borda score tie broken by cluster latest_published_at DESC.
    // Brand-new single-publisher (pubs=1 -> rank 2, recency=1 -> borda 3)
    // vs older 2-publisher (pubs=2 -> rank 1, recency=2 -> borda 3).
    let recency_tie_items = vec![
        TextEvidenceRecord {
            id: "a_old_1".into(),
            symbol: "NVDA".into(),
            source: "finnhub".into(),
            published_at: 1_796_300_000,
            title_or_text: "[Reuters] Nvidia reports quarterly data center surge".into(),
            url: Some("https://example.com/q-surge-1".into()),
        },
        TextEvidenceRecord {
            id: "a_old_2".into(),
            symbol: "NVDA".into(),
            source: "google_news".into(),
            published_at: 1_796_300_100,
            title_or_text: "Nvidia reports quarterly data center surge - Bloomberg".into(),
            url: Some("https://news.google.com/rss/articles/Q_SURGE".into()),
        },
        TextEvidenceRecord {
            id: "z_new_single".into(),
            symbol: "NVDA".into(),
            source: "yahoo".into(),
            published_at: 1_796_310_000,
            title_or_text: "Nvidia launches developer contest for robotics researchers".into(),
            url: Some("https://example.com/contest".into()),
        },
    ];
    let (tbl_rec, _, _, _) = build_untrusted_text_table(recency_tie_items, "H", 10);
    assert_eq!(tbl_rec.rows.len(), 2);
    assert_eq!(tbl_rec.rows[0][0], "H1");
    assert_eq!(
        tbl_rec.rows[0][4].as_str(),
        Some("https://example.com/contest")
    );
    assert_eq!(tbl_rec.rows[1][0], "H2");
    assert_eq!(
        tbl_rec.rows[1][4].as_str(),
        Some("https://example.com/q-surge-1")
    );

    // Part 2: Borda score + latest_published_at ties broken by representative source ASC,
    // then representative article_id ASC.
    let ts = 1_796_350_000;
    let source_and_id_tie_items = vec![
        TextEvidenceRecord {
            id: "b2".into(),
            symbol: "NVDA".into(),
            source: "yahoo".into(),
            published_at: ts,
            title_or_text: "Nvidia signs European sovereign cloud partnership".into(),
            url: Some("https://example.com/y-b2".into()),
        },
        TextEvidenceRecord {
            id: "b1".into(),
            symbol: "NVDA".into(),
            source: "yahoo".into(),
            published_at: ts,
            title_or_text: "Nvidia updates CUDA compiler optimization toolkit".into(),
            url: Some("https://example.com/y-b1".into()),
        },
        TextEvidenceRecord {
            id: "z9".into(),
            symbol: "NVDA".into(),
            source: "seeking_alpha".into(),
            published_at: ts,
            title_or_text: "Nvidia autonomous vehicle fleet reaches milestone".into(),
            url: Some("https://example.com/sa-z9".into()),
        },
    ];

    let (tbl_tie, _, _, _) = build_untrusted_text_table(source_and_id_tie_items.clone(), "H", 10);
    assert_eq!(tbl_tie.rows.len(), 3);
    // seeking_alpha < yahoo, then article_id b1 < b2
    assert_eq!(tbl_tie.rows[0][0], "H1");
    assert_eq!(tbl_tie.rows[0][2], "seeking_alpha");
    assert_eq!(
        tbl_tie.rows[0][4].as_str(),
        Some("https://example.com/sa-z9")
    );
    assert_eq!(tbl_tie.rows[1][0], "H2");
    assert_eq!(tbl_tie.rows[1][2], "yahoo");
    assert_eq!(
        tbl_tie.rows[1][4].as_str(),
        Some("https://example.com/y-b1")
    );
    assert_eq!(tbl_tie.rows[2][0], "H3");
    assert_eq!(tbl_tie.rows[2][2], "yahoo");
    assert_eq!(
        tbl_tie.rows[2][4].as_str(),
        Some("https://example.com/y-b2")
    );

    // Reversed input order produces identical ranking.
    let rev: Vec<TextEvidenceRecord> = source_and_id_tie_items.into_iter().rev().collect();
    let (tbl_tie_rev, _, _, _) = build_untrusted_text_table(rev, "H", 10);
    assert_eq!(tbl_tie_rev.rows, tbl_tie.rows);
}

#[test]
fn untrusted_text_prefers_direct_feed_representative_over_google_syndication() {
    // Same cluster: Google-syndicated copy is newer, but direct publisher feed must win.
    // Between two direct feeds with different timestamps, newest published_at wins.
    let items = vec![
        TextEvidenceRecord {
            id: "00_google_newest".into(),
            symbol: "NVDA".into(),
            source: "google_news".into(),
            published_at: 1_796_400_500,
            title_or_text: "Nvidia acquires inference startup in billion dollar deal - Reuters"
                .into(),
            url: Some("https://news.google.com/rss/articles/ACQ_TRACKING".into()),
        },
        TextEvidenceRecord {
            id: "01_finnhub_older".into(),
            symbol: "NVDA".into(),
            source: "finnhub".into(),
            published_at: 1_796_400_000,
            title_or_text: "[Reuters] Nvidia acquires inference startup in billion dollar deal"
                .into(),
            url: Some("https://finnhub.io/api/news?id=acq-old".into()),
        },
        TextEvidenceRecord {
            id: "02_yahoo_newer_direct".into(),
            symbol: "NVDA".into(),
            source: "yahoo".into(),
            published_at: 1_796_400_200,
            title_or_text: "Nvidia acquires inference startup in billion dollar deal".into(),
            url: Some("https://finance.yahoo.com/news/acq-newer".into()),
        },
    ];
    let (tbl, deduped, _, _) = build_untrusted_text_table(items, "H", 10);
    assert_eq!(tbl.rows.len(), 1);
    assert_eq!(deduped, 2);
    assert_eq!(tbl.rows[0][0], "H1");
    assert_eq!(tbl.rows[0][2], "yahoo");
    assert_eq!(
        tbl.rows[0][4].as_str(),
        Some("https://finance.yahoo.com/news/acq-newer")
    );

    // Within a cluster when two direct feeds tie on published_at, source ASC then article_id ASC wins.
    let rep_tie_items = vec![
        TextEvidenceRecord {
            id: "a1".into(),
            symbol: "NVDA".into(),
            source: "yahoo".into(),
            published_at: 1_796_400_200,
            title_or_text: "Nvidia unveils workstation graphics card lineup".into(),
            url: Some("https://finance.yahoo.com/news/ws-y".into()),
        },
        TextEvidenceRecord {
            id: "z2".into(),
            symbol: "NVDA".into(),
            source: "finnhub".into(),
            published_at: 1_796_400_200,
            title_or_text: "Nvidia unveils workstation graphics card lineup".into(),
            url: Some("https://finnhub.io/api/news?id=ws-f2".into()),
        },
        TextEvidenceRecord {
            id: "z1".into(),
            symbol: "NVDA".into(),
            source: "finnhub".into(),
            published_at: 1_796_400_200,
            title_or_text: "Nvidia unveils workstation graphics card lineup".into(),
            url: Some("https://finnhub.io/api/news?id=ws-f1".into()),
        },
    ];
    let (tbl_rep, deduped_rep, _, _) = build_untrusted_text_table(rep_tie_items, "H", 10);
    assert_eq!(tbl_rep.rows.len(), 1);
    assert_eq!(deduped_rep, 2);
    assert_eq!(tbl_rep.rows[0][2], "finnhub");
    assert_eq!(
        tbl_rep.rows[0][4].as_str(),
        Some("https://finnhub.io/api/news?id=ws-f1")
    );
}

#[test]
fn untrusted_text_borda_edge_cases_empty_single_and_uniform_publishers() {
    // Empty input
    let (empty_tbl, empty_deduped, empty_latest, empty_sources) =
        build_untrusted_text_table(Vec::new(), "H", 10);
    assert_eq!(empty_tbl.rows, [] as [std::vec::Vec<serde_json::Value>; 0]);
    assert_eq!(empty_deduped, 0);
    assert!(empty_latest.is_none());
    assert!(empty_sources.is_empty());

    // Sanitization-only discards (HTML/URL/chrome leaving empty normalized text)
    let discarded = vec![
        TextEvidenceRecord {
            id: "d1".into(),
            symbol: "NVDA".into(),
            source: "finnhub".into(),
            published_at: 1_796_400_000,
            title_or_text: "<b></b> https://spam.example/only-url".into(),
            url: None,
        },
        TextEvidenceRecord {
            id: "d2".into(),
            symbol: "NVDA".into(),
            source: "google_news".into(),
            published_at: 1_796_400_100,
            title_or_text: "[Yahoo] ---".into(),
            url: None,
        },
    ];
    let (disc_tbl, disc_deduped, disc_latest, disc_sources) =
        build_untrusted_text_table(discarded, "H", 10);
    assert_eq!(disc_tbl.rows, [] as [std::vec::Vec<serde_json::Value>; 0]);
    assert_eq!(disc_deduped, 0);
    assert!(disc_latest.is_none());
    assert!(disc_sources.is_empty());

    // Single cluster
    let single = vec![TextEvidenceRecord {
        id: "s1".into(),
        symbol: "NVDA".into(),
        source: "yahoo".into(),
        published_at: 1_796_400_000,
        title_or_text: "Nvidia reports strong quarterly gross margin expansion".into(),
        url: Some("https://finance.yahoo.com/news/margin".into()),
    }];
    let (single_tbl, single_deduped, single_latest, single_sources) =
        build_untrusted_text_table(single, "H", 10);
    assert_eq!(single_tbl.rows.len(), 1);
    assert_eq!(single_deduped, 0);
    assert_eq!(single_tbl.rows[0][0], "H1");
    assert!(single_latest.is_some());
    assert!(single_sources.contains("yahoo"));

    // All clusters have distinct_publishers == 1 -> degrades cleanly to pure recency
    let uniform = vec![
        TextEvidenceRecord {
            id: "u2".into(),
            symbol: "NVDA".into(),
            source: "finnhub".into(),
            published_at: 1_796_302_000,
            title_or_text: "Nvidia opens Munich artificial intelligence research lab".into(),
            url: Some("https://example.com/u2".into()),
        },
        TextEvidenceRecord {
            id: "u4".into(),
            symbol: "NVDA".into(),
            source: "seeking_alpha".into(),
            published_at: 1_796_304_000,
            title_or_text: "Nvidia CFO speaks at semiconductor investor summit".into(),
            url: Some("https://example.com/u4".into()),
        },
        TextEvidenceRecord {
            id: "u1".into(),
            symbol: "NVDA".into(),
            source: "yahoo".into(),
            published_at: 1_796_301_000,
            title_or_text: "Nvidia automotive division partners with Japanese automaker".into(),
            url: Some("https://example.com/u1".into()),
        },
        TextEvidenceRecord {
            id: "u3".into(),
            symbol: "NVDA".into(),
            source: "google_news".into(),
            published_at: 1_796_303_000,
            title_or_text: "Nvidia gaming GPU shipments climb in fourth quarter - CNBC".into(),
            url: Some("https://news.google.com/rss/articles/U3".into()),
        },
    ];
    let (uni_tbl, uni_deduped, _, _) = build_untrusted_text_table(uniform, "H", 10);
    assert_eq!(uni_deduped, 0);
    assert_eq!(uni_tbl.rows.len(), 4);
    assert_eq!(uni_tbl.rows[0][0], "H1");
    assert_eq!(uni_tbl.rows[0][4].as_str(), Some("https://example.com/u4"));
    assert_eq!(uni_tbl.rows[1][0], "H2");
    assert_eq!(
        uni_tbl.rows[1][4].as_str(),
        Some("https://news.google.com/rss/articles/U3")
    );
    assert_eq!(uni_tbl.rows[2][0], "H3");
    assert_eq!(uni_tbl.rows[2][4].as_str(), Some("https://example.com/u2"));
    assert_eq!(uni_tbl.rows[3][0], "H4");
    assert_eq!(uni_tbl.rows[3][4].as_str(), Some("https://example.com/u1"));
}

#[test]
fn snapshot_diff_applies_flag_event_and_metric_thresholds() {
    let previous = TickerSnapshot::new(
        "NVDA".into(),
        "2026-12-03".into(),
        "2026-12-03T08:00:00Z".into(),
        ["wiki_attention_spike".to_string()].into_iter().collect(),
        SnapshotMetrics {
            pe_ttm: Some(20.0),
            attention_z_score: Some(1.0),
            prediction_probabilities: BTreeMap::from([("kalshi:KX1".into(), 50.0)]),
            latest_10q_accession: Some("old-10q".into()),
            ..SnapshotMetrics::default()
        },
    );
    let current = TickerSnapshot::new(
        "NVDA".into(),
        "2026-12-04".into(),
        "2026-12-04T08:00:00Z".into(),
        ["odds_sharp_move".to_string()].into_iter().collect(),
        SnapshotMetrics {
            pe_ttm: Some(21.04),
            attention_z_score: Some(1.75),
            prediction_probabilities: BTreeMap::from([("kalshi:KX1".into(), 58.0)]),
            latest_10q_accession: Some("new-10q".into()),
            ..SnapshotMetrics::default()
        },
    );

    let diff = diff_snapshots(&previous, &current);
    assert_eq!(diff.severity, DiffSeverity::Actionable);
    assert_eq!(diff.added_flags, vec!["odds_sharp_move"]);
    assert_eq!(diff.removed_flags, vec!["wiki_attention_spike"]);
    assert_eq!(diff.new_primary_events[0].event, "10q");
    assert_eq!(diff.material_metric_moves.len(), 3);
    assert_eq!(diff.material_metric_moves[0].metric, "pe_ttm");
    assert_eq!(diff.material_metric_moves[0].kind, MetricMoveKind::Relative);
    assert_eq!(diff.material_metric_moves[1].metric, "attention_z_score");
    assert_eq!(diff.material_metric_moves[1].delta, Some(0.75));
    assert_eq!(
        diff.material_metric_moves[2].metric,
        "prediction_probability:kalshi:KX1"
    );
    assert_eq!(diff.material_metric_moves[2].delta, Some(8.0));
}

#[test]
fn snapshot_diff_handles_availability_zero_baselines_and_minor_changes() {
    let previous = TickerSnapshot::new(
        "ACME".into(),
        "2026-12-03".into(),
        "2026-12-03T08:00:00Z".into(),
        Default::default(),
        SnapshotMetrics {
            pe_ttm: Some(0.0),
            ev_ebitda: Some(10.0),
            ..SnapshotMetrics::default()
        },
    );
    let current = TickerSnapshot::new(
        "ACME".into(),
        "2026-12-04".into(),
        "2026-12-04T08:00:00Z".into(),
        Default::default(),
        SnapshotMetrics {
            pe_ttm: Some(100.0),
            fcf_yield_pct: Some(3.0),
            attention_z_score: Some(0.5),
            ..SnapshotMetrics::default()
        },
    );
    let diff = diff_snapshots(&previous, &current);
    assert!(
        diff.material_metric_moves.iter().any(|change| {
            change.metric == "pe_ttm"
                && change.kind == MetricMoveKind::Absolute
                && change.delta == Some(100.0)
                && change.relative_change_pct.is_none()
        }),
        "a zero valuation baseline must fall back to an absolute move, never an infinite relative move: {:?}",
        diff.material_metric_moves
    );
    assert!(diff.material_metric_moves.iter().any(|change| {
        change.metric == "ev_ebitda" && change.kind == MetricMoveKind::Unavailable
    }));
    assert!(diff.material_metric_moves.iter().any(|change| {
        change.metric == "fcf_yield_pct" && change.kind == MetricMoveKind::NewlyAvailable
    }));

    let unchanged = diff_snapshots(&previous, &previous);
    assert_eq!(unchanged.severity, DiffSeverity::Unchanged);

    let mut minor = previous.clone();
    minor.snapshot_date = "2026-12-04".into();
    minor.metrics.pe_ttm = Some(0.01);
    minor.metrics.ev_ebitda = Some(10.1);
    minor.fingerprint = TickerSnapshot::new(
        minor.symbol.clone(),
        minor.snapshot_date.clone(),
        minor.captured_at.clone(),
        minor.active_flags.clone(),
        minor.metrics.clone(),
    )
    .fingerprint;
    let minor = diff_snapshots(&previous, &minor);
    assert_eq!(minor.severity, DiffSeverity::Minor);
    assert_eq!(
        minor.material_metric_moves,
        [] as [crowd_vs_cash::stats::MetricMove; 0]
    );

    // Zero-baseline insider buy is actionable; tiny near-zero dollar noise and aging-out filings are not.
    let quiet_insider = TickerSnapshot::new(
        "ACME".into(),
        "2026-12-03".into(),
        "2026-12-03T08:00:00Z".into(),
        Default::default(),
        SnapshotMetrics {
            insider_net_30d_usd: Some(0.0),
            latest_form4_accession: Some("old-form4".into()),
            latest_10k_accession: Some("old-10k".into()),
            ..SnapshotMetrics::default()
        },
    );
    let active_insider = TickerSnapshot::new(
        "ACME".into(),
        "2026-12-04".into(),
        "2026-12-04T08:00:00Z".into(),
        Default::default(),
        SnapshotMetrics {
            insider_net_30d_usd: Some(5_000_000.0),
            latest_form4_accession: None,
            latest_10k_accession: None,
            ..SnapshotMetrics::default()
        },
    );
    let insider_diff = diff_snapshots(&quiet_insider, &active_insider);
    assert_eq!(insider_diff.severity, DiffSeverity::Actionable);
    assert!(
        insider_diff.new_primary_events.is_empty(),
        "filings aging out to None must not trigger new_primary_events"
    );
    assert!(insider_diff.material_metric_moves.iter().any(|change| {
        change.metric == "insider_net_30d_usd"
            && change.kind == MetricMoveKind::Absolute
            && change.delta == Some(5_000_000.0)
    }));

    let small_prev = TickerSnapshot::new(
        "ACME".into(),
        "2026-12-03".into(),
        "2026-12-03T08:00:00Z".into(),
        Default::default(),
        SnapshotMetrics {
            insider_net_30d_usd: Some(100.0),
            ..SnapshotMetrics::default()
        },
    );
    let small_curr = TickerSnapshot::new(
        "ACME".into(),
        "2026-12-04".into(),
        "2026-12-04T08:00:00Z".into(),
        Default::default(),
        SnapshotMetrics {
            insider_net_30d_usd: Some(110.0),
            ..SnapshotMetrics::default()
        },
    );
    let small_diff = diff_snapshots(&small_prev, &small_curr);
    assert_eq!(small_diff.severity, DiffSeverity::Minor);
    assert_eq!(
        small_diff.material_metric_moves,
        [] as [crowd_vs_cash::stats::MetricMove; 0]
    );
}

#[test]
fn snapshot_diff_guards_negative_sign_flip_and_near_zero_relative_bases() {
    let mk_snap = |date: &str, pe: Option<f64>, ev: Option<f64>| {
        TickerSnapshot::new(
            "ACME".into(),
            date.into(),
            format!("{date}T08:00:00Z"),
            Default::default(),
            SnapshotMetrics {
                pe_ttm: pe,
                ev_ebitda: ev,
                ..SnapshotMetrics::default()
            },
        )
    };

    // Near-zero negative -> small positive (-0.001 -> 0.5) & near-zero positive (0.1 -> 0.3)
    // must be suppressed rather than exploding into +50,000% / +200% relative moves.
    let near_zero_diff = diff_snapshots(
        &mk_snap("2026-12-03", Some(-0.001), Some(0.1)),
        &mk_snap("2026-12-04", Some(0.5), Some(0.3)),
    );
    assert!(
        near_zero_diff.material_metric_moves.is_empty(),
        "near-zero valuation moves below 1.0x floor must not emit relative explosions: {:?}",
        near_zero_diff.material_metric_moves
    );

    // Negative base (-50 -> -20) and sign-flip (-10 -> +15) must fall back to Absolute
    // with relative_change_pct = None instead of misleading +60% or -250%.
    let neg_and_flip = diff_snapshots(
        &mk_snap("2026-12-03", Some(-50.0), Some(-10.0)),
        &mk_snap("2026-12-04", Some(-20.0), Some(15.0)),
    );
    assert_eq!(
        neg_and_flip.material_metric_moves,
        vec![
            crowd_vs_cash::stats::MetricMove {
                metric: "pe_ttm".into(),
                kind: MetricMoveKind::Absolute,
                previous_value: Some(-50.0),
                current_value: Some(-20.0),
                delta: Some(30.0),
                relative_change_pct: None,
                unit: crowd_vs_cash::stats::MetricUnit::Ratio,
            },
            crowd_vs_cash::stats::MetricMove {
                metric: "ev_ebitda".into(),
                kind: MetricMoveKind::Absolute,
                previous_value: Some(-10.0),
                current_value: Some(15.0),
                delta: Some(25.0),
                relative_change_pct: None,
                unit: crowd_vs_cash::stats::MetricUnit::Ratio,
            },
        ]
    );
}

#[test]
fn snapshot_fingerprint_is_canonical_and_independent_of_capture_time() {
    let metrics = SnapshotMetrics {
        pe_ttm: Some(0.0),
        ev_ebitda: Some(f64::NAN),
        prediction_probabilities: BTreeMap::from([
            ("kalshi:B".into(), 60.0),
            ("polymarket:A".into(), 40.0),
        ]),
        ..SnapshotMetrics::default()
    };
    let first = TickerSnapshot::new(
        "NVDA".into(),
        "2026-12-04".into(),
        "2026-12-04T08:00:00Z".into(),
        ["z_flag".to_string(), "a_flag".to_string()]
            .into_iter()
            .collect(),
        metrics.clone(),
    );
    let mut later_metrics = metrics;
    later_metrics.pe_ttm = Some(-0.0);
    let later = TickerSnapshot::new(
        "NVDA".into(),
        "2026-12-04".into(),
        "2026-12-04T18:00:00Z".into(),
        ["a_flag".to_string(), "z_flag".to_string()]
            .into_iter()
            .collect(),
        later_metrics,
    );
    assert_eq!(first.fingerprint, later.fingerprint);
    assert_eq!(
        first.to_record().active_flags_json,
        "[\"a_flag\",\"z_flag\"]"
    );
    assert_eq!(
        first.to_record().metrics_json,
        later.to_record().metrics_json
    );
}

#[test]
fn ticker_dossier_json_schema_has_descriptions_on_every_field() {
    let schema = schemars::schema_for!(TickerDossier);
    let val = serde_json::to_value(&schema).unwrap();

    fn check_properties(node: &serde_json::Value, path: &str) {
        if let Some(props) = node.get("properties").and_then(|p| p.as_object()) {
            for (k, v) in props {
                let field_path = format!("{path}.{k}");
                let has_desc = v
                    .get("description")
                    .and_then(|d| d.as_str())
                    .is_some_and(|s| !s.trim().is_empty());
                assert!(has_desc, "missing schemars description on {field_path}");
                check_properties(v, &field_path);
            }
        }
    }

    check_properties(&val, "TickerDossier");
    if let Some(defs) = val.get("$defs").and_then(|d| d.as_object()) {
        for (name, def_val) in defs {
            check_properties(def_val, name);
        }
    }
}

#[tokio::test]
async fn snapshot_diff_services_support_baselines_statuses_and_watchlists_without_writes() {
    let db = common::db().await;
    for symbol in ["NVDA", "AMD"] {
        db.watch_ticker(
            &TickerMetadata {
                symbol: symbol.into(),
                name: symbol.into(),
                cik: None,
                wiki_slug: None,
                added_at: 1,
            },
            "2026-12-01T00:00:00Z",
        )
        .await
        .unwrap();
    }
    let svc = common::svc_with_db(db.clone());

    let empty = svc.get_ticker_diff("nvda", None).await.unwrap();
    assert_eq!(empty.status, SnapshotDiffStatus::NoSnapshots);

    for (symbol, date, pe) in [
        ("NVDA", "2026-01-01", 10.0),
        ("NVDA", "2026-01-24", 11.0),
        ("NVDA", "2026-01-30", 12.0),
        ("NVDA", "2026-01-31", 13.0),
        ("AMD", "2026-01-31", 20.0),
    ] {
        let snapshot = TickerSnapshot::new(
            symbol.into(),
            date.into(),
            format!("{date}T12:00:00Z"),
            Default::default(),
            SnapshotMetrics {
                pe_ttm: Some(pe),
                ..SnapshotMetrics::default()
            },
        );
        db.upsert_snapshot(&snapshot.to_record()).await.unwrap();
    }

    for (since, expected) in [
        ("last", "2026-01-30"),
        ("7d", "2026-01-24"),
        ("30d", "2026-01-01"),
        ("2026-01-20", "2026-01-01"),
    ] {
        let report = svc.get_ticker_diff("NVDA", Some(since)).await.unwrap();
        assert_eq!(report.status, SnapshotDiffStatus::Ready);
        assert_eq!(report.baseline_snapshot_date.as_deref(), Some(expected));
        assert_eq!(report.current_snapshot_date.as_deref(), Some("2026-01-31"));
        assert!(report.diff.is_some());
    }

    let no_baseline = svc.get_ticker_diff("AMD", None).await.unwrap();
    assert_eq!(no_baseline.status, SnapshotDiffStatus::NoBaseline);
    assert!(no_baseline.diff.is_none());
    assert!(svc.get_ticker_diff("NVDA", Some("0d")).await.is_err());

    // Large lookback and explicit dates on/after the latest snapshot return NoBaseline without panicking.
    for since in ["999999999999d", "2026-01-31", "2026-02-10"] {
        let report = svc.get_ticker_diff("NVDA", Some(since)).await.unwrap();
        assert_eq!(report.status, SnapshotDiffStatus::NoBaseline);
        assert!(report.diff.is_none());
    }

    // Read-only scan_watchlist must not fabricate new snapshots for watched tickers.
    svc.scan_watchlist("flag_count", 20).await.unwrap();
    let nvda_after_scan = db.get_latest_snapshot("NVDA").await.unwrap().unwrap();
    assert_eq!(nvda_after_scan.snapshot_date, "2026-01-31");
    let amd_after_scan = db.get_latest_snapshot("AMD").await.unwrap().unwrap();
    assert_eq!(amd_after_scan.snapshot_date, "2026-01-31");

    // Empty watchlist still validates invalid `since`.
    let empty_db = common::db().await;
    let empty_svc = common::svc_with_db(empty_db);
    assert!(empty_svc.get_watchlist_diff(Some("bad")).await.is_err());

    let watchlist = svc.get_watchlist_diff(Some("7d")).await.unwrap();
    assert_eq!(watchlist.len(), 2);
    assert!(
        watchlist.iter().any(|report| {
            report.symbol == "NVDA" && report.status == SnapshotDiffStatus::Ready
        })
    );
    assert!(watchlist.iter().any(|report| {
        report.symbol == "AMD" && report.status == SnapshotDiffStatus::NoBaseline
    }));

    let latest = db.get_latest_snapshot("NVDA").await.unwrap().unwrap();
    assert_eq!(latest.captured_at, "2026-01-31T12:00:00Z");
    assert_eq!(
        latest.metrics_json,
        TickerSnapshot::new(
            "NVDA".into(),
            "2026-01-31".into(),
            "2026-01-31T12:00:00Z".into(),
            Default::default(),
            SnapshotMetrics {
                pe_ttm: Some(13.0),
                ..SnapshotMetrics::default()
            },
        )
        .to_record()
        .metrics_json
    );
}

#[tokio::test]
async fn snapshot_metric_extractors_compute_insider_filings_and_log_mad_z() {
    let empty_insiders = compute_insider_stats(&[], true, 30);
    assert_eq!(empty_insiders.net_30d_usd, Some(0.0));
    assert_eq!(empty_insiders.latest_accession_no, None);

    let txs = vec![
        InsiderTxRecord {
            accession_no: "0001-26-000001".into(),
            line_idx: 0,
            symbol: "ACME".into(),
            filing_date: "2026-01-05".into(),
            trade_date: "2026-01-01".into(),
            insider_name: "Old Buyer".into(),
            insider_title: "CEO".into(),
            tx_code: "P".into(),
            shares: 1000.0,
            price: 10.0,
            usd_value: 10_000.0,
            is_10b5_1: false,
            is_corporate_insider: true,
            is_ten_pct_owner: false,
            ownership_type: "D".into(),
            nature_of_ownership: None,
            post_tx_shares: Some(5000.0),
            rpt_owner_cik: None,
            is_amendment: false,
            pre_tx_shares: None,
            is_plan_flagged: false,
            is_footnote_10b5_1: false,
            is_tax_withholding: false,
            ..Default::default()
        },
        InsiderTxRecord {
            accession_no: "0001-26-000002".into(),
            line_idx: 0,
            symbol: "ACME".into(),
            filing_date: "2026-02-12".into(),
            trade_date: "2026-02-10".into(),
            insider_name: "Recent Buyer".into(),
            insider_title: "CFO".into(),
            tx_code: "P".into(),
            shares: 5000.0,
            price: 100.0,
            usd_value: 500_000.0,
            is_10b5_1: false,
            is_corporate_insider: true,
            is_ten_pct_owner: false,
            ownership_type: "D".into(),
            nature_of_ownership: None,
            post_tx_shares: Some(10_000.0),
            rpt_owner_cik: None,
            is_amendment: false,
            pre_tx_shares: None,
            is_plan_flagged: false,
            is_footnote_10b5_1: false,
            is_tax_withholding: false,
            ..Default::default()
        },
        InsiderTxRecord {
            accession_no: "0001-26-000003".into(),
            line_idx: 0,
            symbol: "ACME".into(),
            filing_date: "2026-02-13".into(),
            trade_date: "2026-02-11".into(),
            insider_name: "Recent Seller".into(),
            insider_title: "COO".into(),
            tx_code: "S".into(),
            shares: 1000.0,
            price: 100.0,
            usd_value: 100_000.0,
            is_10b5_1: false,
            is_corporate_insider: true,
            is_ten_pct_owner: false,
            ownership_type: "D".into(),
            nature_of_ownership: None,
            post_tx_shares: Some(9000.0),
            rpt_owner_cik: None,
            is_amendment: false,
            pre_tx_shares: None,
            is_plan_flagged: false,
            is_footnote_10b5_1: false,
            is_tax_withholding: false,
            ..Default::default()
        },
    ];
    let insiders = compute_insider_stats(&txs, true, 30);
    assert_eq!(insiders.net_30d_usd, Some(400_000.0));
    assert_eq!(
        insiders.latest_accession_no.as_deref(),
        Some("0001-26-000003")
    );

    let wiki = compute_wiki_stats(
        &synthetic_daily_rows(60),
        Some("Nvidia".into()),
        "NVDA",
        "Nvidia",
    );
    assert!(wiki.log_mad_z.is_some_and(|z| z > 0.0));

    let flat_rows: Vec<DailyMetricRow> = (0..40)
        .map(|i| DailyMetricRow {
            symbol: "FLAT".into(),
            trade_date: (NaiveDate::from_ymd_opt(2026, 12, 4).unwrap() - Duration::days(39 - i))
                .format("%Y-%m-%d")
                .to_string(),
            wiki_views: Some(500),
            finra_short_vol: None,
            finra_total_vol: None,
            finra_short_ratio: None,
            updated_at: 1,
        })
        .collect();
    let flat_wiki = compute_wiki_stats(&flat_rows, Some("Flat_Corp".into()), "FLAT", "Flat Corp");
    assert_eq!(flat_wiki.log_mad_z, None);

    let db = common::db().await;
    let rec = TickerRecord {
        symbol: "ACME".into(),
        name: "Acme Corp".into(),
        cik: Some("0000000001".into()),
        wiki_slug: None,
        added_at: 1,
        watched_at: None,
    };
    db.upsert_cached_ticker(&rec.metadata()).await.unwrap();
    let now = Utc::now().timestamp();
    db.upsert_text_evidence(&[
        TextEvidenceRecord {
            id: "sec_filing:acc-10q".into(),
            symbol: "ACME".into(),
            source: "sec_filing".into(),
            published_at: now - 86_400,
            title_or_text: "10-Q: Quarterly Financial Report".into(),
            url: None,
        },
        TextEvidenceRecord {
            id: "sec_filing:acc-10k".into(),
            symbol: "ACME".into(),
            source: "sec_filing".into(),
            published_at: now - 172_800,
            title_or_text: "10-K: Annual Financial Report".into(),
            url: None,
        },
    ])
    .await
    .unwrap();
    let svc = common::svc_with_db(db.clone());
    let dossier = svc.build_ticker_dossier(&rec, false, vec![]).await.unwrap();
    assert_eq!(
        dossier
            .market_context
            .recent_filings
            .latest_10q_accession
            .as_deref(),
        Some("sec_filing:acc-10q")
    );
    assert_eq!(
        dossier
            .market_context
            .recent_filings
            .latest_10k_accession
            .as_deref(),
        Some("sec_filing:acc-10k")
    );
    let stored =
        TickerSnapshot::from_record(db.get_latest_snapshot("ACME").await.unwrap().unwrap())
            .unwrap();
    assert_eq!(
        stored.metrics.latest_10q_accession.as_deref(),
        Some("sec_filing:acc-10q")
    );
    assert_eq!(
        stored.metrics.latest_10k_accession.as_deref(),
        Some("sec_filing:acc-10k")
    );
}

#[test]
fn form4_rejects_non_issuer_holding_company_trades_and_handles_per_tx_10b5_1_negation() {
    // 1. Berkshire Hathaway (CIK 0001067983) reporting a purchase of Occidental Petroleum (CIK 0000797468).
    // When syncing BRK.B (target CIK 0001067983), `<issuerCik>` != target -> MUST be rejected!
    let brk_oxy_xml = r#"<?xml version="1.0"?>
<ownershipDocument>
  <issuer>
    <issuerCik>0000797468</issuerCik>
    <issuerName>OCCIDENTAL PETROLEUM CORP</issuerName>
    <issuerTradingSymbol>OXY</issuerTradingSymbol>
  </issuer>
  <reportingOwner>
    <reportingOwnerId>
      <rptOwnerCik>0001067983</rptOwnerCik>
      <rptOwnerName>BERKSHIRE HATHAWAY INC</rptOwnerName>
    </reportingOwnerId>
    <reportingOwnerRelationship>
      <isDirector>0</isDirector>
      <isOfficer>0</isOfficer>
      <isTenPercentOwner>1</isTenPercentOwner>
    </reportingOwnerRelationship>
  </reportingOwner>
  <nonDerivativeTable>
    <nonDerivativeTransaction>
      <transactionDate><value>2026-11-18</value></transactionDate>
      <transactionCoding><transactionCode>P</transactionCode></transactionCoding>
      <transactionAmounts>
        <transactionShares><value>500000</value></transactionShares>
        <transactionPricePerShare><value>52.00</value></transactionPricePerShare>
      </transactionAmounts>
    </nonDerivativeTransaction>
  </nonDerivativeTable>
</ownershipDocument>"#;

    let rejected = edgar::parse_form4_xml_strict(
        brk_oxy_xml,
        "0000950170-26-000010",
        "BRK.B",
        Some("0001067983"),
        "2026-11-20",
        false,
    );
    assert!(!rejected.issuer_matches);
    assert!(rejected.transactions.is_empty());

    // When syncing OXY (target CIK 0000797468), it matches issuer, but is a 10%-owner-only trade
    // (NOT officer/director) -> must be routed to `ten_pct_owner_summary`, NOT `discretionary_buys`!
    let accepted_oxy = edgar::parse_form4_xml_strict(
        brk_oxy_xml,
        "0000950170-26-000010",
        "OXY",
        Some("0000797468"),
        "2026-11-20",
        false,
    );
    assert!(accepted_oxy.issuer_matches);
    assert_eq!(accepted_oxy.transactions.len(), 1);
    assert!(!accepted_oxy.transactions[0].is_corporate_insider);
    assert!(accepted_oxy.transactions[0].is_ten_pct_owner);

    let ins_oxy = compute_insider_stats(&accepted_oxy.transactions, true, 60);
    assert_eq!(ins_oxy.discretionary_buys.tx_count, 0);
    let ten_pct = ins_oxy
        .ten_pct_owner_summary
        .expect("10% owner summary present");
    assert!((ten_pct.buys_usd - 26_000_000.0).abs() < 1e-4);

    // 2. Mixed Form 4 with multiple reportingOwner blocks, self-closing `<footnoteId id="F1"/>`,
    // negated 10b5-1 footnote (`F2`), and an equity swap line that must be dropped.
    let mixed_xml = r#"<?xml version="1.0"?>
<ownershipDocument>
  <aff10b5One>1</aff10b5One>
  <issuer>
    <issuerCik>0001045810</issuerCik>
    <issuerTradingSymbol>NVDA</issuerTradingSymbol>
  </issuer>
  <reportingOwner>
    <reportingOwnerId>
      <rptOwnerCik>0001197649</rptOwnerCik>
      <rptOwnerName>JENSEN HUANG</rptOwnerName>
    </reportingOwnerId>
    <reportingOwnerRelationship>
      <isDirector>1</isDirector>
      <isOfficer>1</isOfficer>
      <officerTitle>President and CEO</officerTitle>
    </reportingOwnerRelationship>
  </reportingOwner>
  <reportingOwner>
    <reportingOwnerId>
      <rptOwnerCik>0009999999</rptOwnerCik>
      <rptOwnerName>HUANG FAMILY TRUST</rptOwnerName>
    </reportingOwnerId>
    <reportingOwnerRelationship>
      <isDirector>0</isDirector>
      <isOfficer>0</isOfficer>
      <isTenPercentOwner>0</isTenPercentOwner>
    </reportingOwnerRelationship>
  </reportingOwner>
  <nonDerivativeTable>
    <nonDerivativeTransaction>
      <transactionDate><value>2026-11-20</value></transactionDate>
      <transactionCoding>
        <transactionCode>S</transactionCode>
        <equitySwapInvolved>0</equitySwapInvolved>
        <footnoteId id="F1"/>
      </transactionCoding>
      <transactionAmounts>
        <transactionShares><value>10000</value></transactionShares>
        <transactionPricePerShare><value>140.00</value></transactionPricePerShare>
        <transactionAcquiredDisposedCode><value>D</value></transactionAcquiredDisposedCode>
      </transactionAmounts>
      <postTransactionAmounts>
        <sharesOwnedFollowingTransaction><value>90000</value></sharesOwnedFollowingTransaction>
      </postTransactionAmounts>
      <ownershipNature>
        <directOrIndirectOwnership><value>I</value></directOrIndirectOwnership>
        <natureOfOwnership><value>By Family Trust</value></natureOfOwnership>
      </ownershipNature>
    </nonDerivativeTransaction>
    <nonDerivativeTransaction>
      <transactionDate><value>2026-11-21</value></transactionDate>
      <transactionCoding>
        <transactionCode>P</transactionCode>
        <equitySwapInvolved>0</equitySwapInvolved>
        <footnoteId id="F2"/>
      </transactionCoding>
      <transactionAmounts>
        <transactionShares><value>5000</value></transactionShares>
        <transactionPricePerShare><value>138.00</value></transactionPricePerShare>
        <transactionAcquiredDisposedCode><value>A</value></transactionAcquiredDisposedCode>
      </transactionAmounts>
      <postTransactionAmounts>
        <sharesOwnedFollowingTransaction><value>55000</value></sharesOwnedFollowingTransaction>
      </postTransactionAmounts>
    </nonDerivativeTransaction>
    <nonDerivativeTransaction>
      <transactionDate><value>2026-11-22</value></transactionDate>
      <transactionCoding>
        <transactionCode>S</transactionCode>
        <equitySwapInvolved>1</equitySwapInvolved>
      </transactionCoding>
      <transactionAmounts>
        <transactionShares><value>50000</value></transactionShares>
        <transactionPricePerShare><value>145.00</value></transactionPricePerShare>
      </transactionAmounts>
    </nonDerivativeTransaction>
  </nonDerivativeTable>
  <footnotes>
    <footnote id="F1">Sale effected pursuant to a Rule 10b5-1 trading plan adopted in March 2026.</footnote>
    <footnote id="F2">Open market purchase; transaction was not pursuant to a Rule 10b5-1 plan.</footnote>
  </footnotes>
</ownershipDocument>"#;

    let res = edgar::parse_form4_xml_strict(
        mixed_xml,
        "0001045810-26-000111",
        "NVDA",
        Some("0001045810"),
        "2026-11-23",
        false,
    );
    assert!(res.issuer_matches);
    assert_eq!(
        res.transactions.len(),
        2,
        "equity swap row must be excluded"
    );
    // Multi-owner preservation: trailing trust must NOT wipe out CEO flags
    assert!(res.transactions[0].is_corporate_insider);
    assert_eq!(res.transactions[0].insider_name, "JENSEN HUANG");
    assert!(
        res.transactions[0]
            .insider_title
            .contains("President and CEO")
    );
    // Row 0 linked F1 -> 10b5-1 = true; Row 1 linked F2 (negated) -> 10b5-1 = false!
    assert!(res.transactions[0].is_10b5_1);
    assert!(!res.transactions[1].is_10b5_1);

    // 3. Deduplication of 4/A amendments & joint indirect filings
    let mut dup_batch = res.transactions.clone();
    let mut joint_copy = res.transactions[0].clone();
    joint_copy.accession_no = "0001045810-26-000112".into();
    joint_copy.insider_name = "TRUSTEE CO".into();
    joint_copy.is_corporate_insider = false;
    dup_batch.push(joint_copy);
    let mut amend = res.transactions[1].clone();
    amend.accession_no = "0001045810-26-000115".into();
    amend.filing_date = "2026-11-25".into();
    amend.is_amendment = true;
    amend.price = 138.50;
    amend.usd_value = 5000.0 * 138.50;
    dup_batch.push(amend);

    let deduped = edgar::dedup_form4_transactions(dup_batch);
    assert_eq!(
        deduped.len(),
        2,
        "joint indirect duplicate and superseded Form 4 must be removed"
    );
    assert!(
        deduped
            .iter()
            .any(|t| t.is_amendment && (t.price - 138.50).abs() < 1e-6)
    );
}

#[test]
fn form4_other_filers_are_excluded_and_cluster_windows_do_not_chain() {
    let xml = r"<ownershipDocument>
      <issuer><issuerCik>0001045810</issuerCik><issuerTradingSymbol>NVDA</issuerTradingSymbol></issuer>
      <reportingOwner>
        <reportingOwnerId><rptOwnerName>OTHER FILER</rptOwnerName></reportingOwnerId>
        <reportingOwnerRelationship>
          <isDirector>0</isDirector><isOfficer>0</isOfficer>
          <isTenPercentOwner>0</isTenPercentOwner><isOther>1</isOther>
        </reportingOwnerRelationship>
      </reportingOwner>
      <nonDerivativeTable><nonDerivativeTransaction>
        <transactionDate><value>2026-01-01</value></transactionDate>
        <transactionCoding><transactionCode>P</transactionCode></transactionCoding>
        <transactionAmounts>
          <transactionShares><value>100</value></transactionShares>
          <transactionPricePerShare><value>10</value></transactionPricePerShare>
        </transactionAmounts>
      </nonDerivativeTransaction></nonDerivativeTable>
    </ownershipDocument>";
    let parsed = edgar::parse_form4_xml_strict(
        xml,
        "0001045810-26-000001",
        "NVDA",
        Some("0001045810"),
        "2026-01-02",
        false,
    );
    assert_eq!(parsed.transactions.len(), 1);
    assert!(!parsed.transactions[0].is_corporate_insider);
    assert!(!parsed.transactions[0].is_ten_pct_owner);
    let stats = compute_insider_stats(&parsed.transactions, true, 60);
    assert_eq!(stats.discretionary_buys.tx_count, 0);
    assert_eq!(stats.discretionary_buys.total_usd, 0.0);
    assert!(stats.ten_pct_owner_summary.is_none());

    let template = parsed.transactions[0].clone();
    let tx = |date: &str, name: &str| InsiderTxRecord {
        trade_date: date.into(),
        insider_name: name.into(),
        is_corporate_insider: true,
        ..template.clone()
    };
    let chained = [
        tx("2026-01-01", "A"),
        tx("2026-01-10", "B"),
        tx("2026-01-20", "C"),
        tx("2026-01-30", "D"),
        tx("2026-02-09", "E"),
    ];
    let refs: Vec<&InsiderTxRecord> = chained.iter().collect();
    assert_eq!(crowd_vs_cash::stats::count_14d_clusters(&refs), 2);
}

#[test]
fn deterministic_8k_summary_strips_ixbrl_hidden_and_extracts_exhibit_99_1() {
    let html_502 = r"<html><head><style>.x{color:red}</style></head><body>
      <ix:header><ix:hidden>0001045810 2026-11-20 FALSE 8-K</ix:hidden></ix:header>
      <p>Item 5.02 Departure of Directors or Certain Officers; Election of Directors.</p>
      <p>On November 18, 2026, Acme Corp appointed Jane Doe as Chief Financial Officer effective December 1, 2026, succeeding retiring CFO John Smith. Additional compensation terms follow.</p>
      <p>The information furnished under this item shall not be deemed filed for purposes of Section 18.</p>
      <p>SIGNATURES</p>
    </body></html>";

    let summary = edgar::extract_8k_one_line_summary(html_502, &["5.02".to_string()]).unwrap();
    assert!(summary.contains("appointed Jane Doe as Chief Financial Officer"));
    assert!(
        !summary.contains("0001045810"),
        "ix:hidden block must be stripped"
    );

    let html_202 = r#"<html><body>
      <p>Item 9.01 Financial Statements and Exhibits.</p>
      <a href="acme-ex99_1.htm">Exhibit 99.1 Press Release</a>
    </body></html>"#;
    assert_eq!(
        edgar::find_exhibit_99_1_href(html_202).as_deref(),
        Some("acme-ex99_1.htm")
    );

    let ex99 = r"<html><body>
      <p>Exhibit 99.1</p>
      <p>FOR IMMEDIATE RELEASE</p>
      <h1>Acme Corp Reports Q3 FY26 Revenue of $3.12 Billion (+14% YoY) and Raises Full-Year Margin Guidance</h1>
      <p>Investor Contact: ir@acme.example</p>
    </body></html>";
    let headline = edgar::extract_exhibit_99_1_headline(ex99).unwrap();
    assert!(headline.contains("Reports Q3 FY26 Revenue of $3.12 Billion"));
}

#[test]
fn expanded_xbrl_derives_ytd_cash_flows_and_computes_valuation_anchors_with_guards() {
    let xbrl_json = r#"{
      "entityName": "QUALITY CO",
      "facts": {
        "us-gaap": {
          "Revenues": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-12-31","val":10000000000,"fp":"FY","form":"10-K","filed":"2026-02-15"},
            {"start":"2025-01-01","end":"2025-09-30","val":7200000000,"fp":"Q3","form":"10-Q","filed":"2025-11-01"}
          ]}},
          "OperatingIncomeLoss": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-12-31","val":2500000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "NetIncomeLoss": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-12-31","val":2000000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "DepreciationDepletionAndAmortization": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-03-31","val":100000000,"fp":"Q1","form":"10-Q","filed":"2025-05-01"},
            {"start":"2025-01-01","end":"2025-06-30","val":210000000,"fp":"Q2","form":"10-Q","filed":"2025-08-01"},
            {"start":"2025-01-01","end":"2025-09-30","val":330000000,"fp":"Q3","form":"10-Q","filed":"2025-11-01"},
            {"start":"2025-01-01","end":"2025-12-31","val":500000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "NetCashProvidedByUsedInOperatingActivities": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-12-31","val":2800000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "PaymentsToAcquirePropertyPlantAndEquipment": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-12-31","val":400000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "PaymentsForRepurchaseOfCommonStock": {"units": {"USD": [
            {"start":"2025-01-01","end":"2025-12-31","val":1200000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "CashCashEquivalentsAndShortTermInvestments": {"units": {"USD": [
            {"end":"2025-12-31","val":6000000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "LongTermDebtNoncurrent": {"units": {"USD": [
            {"end":"2025-12-31","val":2000000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "DebtCurrent": {"units": {"USD": [
            {"end":"2025-12-31","val":500000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "StockholdersEquity": {"units": {"USD": [
            {"end":"2025-12-31","val":10000000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}},
          "WeightedAverageNumberOfDilutedSharesOutstanding": {"units": {"shares": [
            {"start":"2025-01-01","end":"2025-12-31","val":500000000,"fp":"FY","form":"10-K","filed":"2026-02-15"}
          ]}}
        }
      }
    }"#;

    let rows = edgar::parse_xbrl_company_facts_json(xbrl_json, "QUAL").unwrap();
    let q4 = rows
        .iter()
        .find(|r| r.period_end == "2025-12-31" && r.fiscal_period == "Q4")
        .expect("derived standalone Q4 must exist");
    assert!((q4.revenue_usd.unwrap() - 2_800_000_000.0).abs() < 1.0);
    assert!((q4.da_usd.unwrap() - 170_000_000.0).abs() < 1.0);

    let q2 = rows
        .iter()
        .find(|r| r.period_end == "2025-06-30" && r.fiscal_period == "Q2")
        .expect("derived standalone Q2 CFS D&A must exist");
    assert!((q2.da_usd.unwrap() - 110_000_000.0).abs() < 1.0);

    let fh_metric_json = r#"{
      "symbol": "QUAL",
      "metric": {
        "peTTM": 15.0,
        "forwardPE": 13.5,
        "pbAnnual": 3.0,
        "operatingMarginTTM": 25.0,
        "52WeekHigh": 75.0,
        "52WeekLow": 50.0,
        "marketCapitalization": 30000.0
      },
      "series": {
        "annual": {
          "pe": [
            {"period":"2025-12-31","v":24.0},
            {"period":"2024-12-31","v":26.0},
            {"period":"2023-12-31","v":22.0},
            {"period":"2022-12-31","v":20.0},
            {"period":"2021-12-31","v":25.0}
          ]
        }
      }
    }"#;
    let val_cache = finnhub::parse_basic_financials_json(fh_metric_json, "QUAL")
        .unwrap()
        .unwrap();
    let quote = MarketQuoteRecord {
        symbol: "QUAL".into(),
        source: "finnhub".into(),
        price: 60.0,
        change: Some(1.0),
        change_pct: Some(1.69),
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(1_796_300_000),
        updated_at: 1_796_300_000,
    };

    let v = compute_valuation_stats(Some(&quote), Some(&val_cache), &rows);
    assert_eq!(v.status, MetricStatus::Ok);
    assert_eq!(v.pe_ttm, Some(15.0));
    assert_eq!(v.forward_pe, Some(13.5));
    assert_eq!(v.pe_ttm_5y_median, Some(24.0));
    assert_eq!(
        v.pe_ttm_5y_pctl,
        Some(0.0),
        "15x vs [20..26] must be 0th percentile"
    );
    assert!((v.ev_ebitda.unwrap() - 8.83).abs() < 0.02);
    assert!((v.fcf_yield_pct.unwrap() - 8.0).abs() < 0.01);
    assert!((v.net_cash_pct_mcap.unwrap() - 11.67).abs() < 0.02);
    assert!((v.gross_buyback_yield_pct.unwrap() - 4.0).abs() < 0.01);
}

#[test]
fn news_velocity_dedups_syndication_fires_spike_and_classifies_catalysts() {
    let now_ts = Utc
        .with_ymd_and_hms(2026, 12, 4, 16, 0, 0)
        .unwrap()
        .timestamp();
    let mut rows: Vec<TextEvidenceRecord> = Vec::new();

    for d in (4..=64).step_by(5) {
        rows.push(TextEvidenceRecord {
            id: format!("base_{d}"),
            symbol: "ACME".into(),
            source: "finnhub".into(),
            published_at: now_ts - d * 86_400,
            title_or_text: format!("[Reuters] Acme routine regional warehouse update #{d}"),
            url: Some(format!("https://reuters.com/acme-{d}")),
        });
    }

    let burst_headlines = [
        (
            "[Bloomberg] Why Acme stock is surging in retail chatter today",
            "https://bloomberg.com/1?utm_source=x",
        ),
        (
            "Why Acme stock is surging in retail chatter today - Bloomberg",
            "https://bloomberg.com/1?utm_source=y",
        ),
        (
            "[CNBC] Traders pile into Acme momentum trade ahead of holiday week",
            "https://cnbc.com/2",
        ),
        (
            "[MarketWatch] Is Acme the next big meme rally on Wall Street?",
            "https://mw.com/3",
        ),
        (
            "[Barrons] Retail investors debate Acme valuation after sharp run",
            "https://barrons.com/4",
        ),
        (
            "[Yahoo] Three reasons Acme shares are trending across social media",
            "https://yahoo.com/5",
        ),
        (
            "[Reuters] Acme shares climb for fifth straight session on heavy buzz",
            "https://reuters.com/6",
        ),
    ];
    for (i, (title, url)) in burst_headlines.iter().enumerate() {
        rows.push(TextEvidenceRecord {
            id: format!("burst_{i}"),
            symbol: "ACME".into(),
            source: "finnhub".into(),
            published_at: now_ts - (i as i64) * 3_600,
            title_or_text: (*title).to_string(),
            url: Some((*url).to_string()),
        });
    }

    let vel = compute_news_velocity_stats(&rows, "finnhub", "ACME", "Acme", &[], now_ts, None);
    assert_eq!(vel.status, MetricStatus::Ok);
    assert_eq!(
        vel.unique_clusters_3d,
        Some(6),
        "canonical URL duplicate must collapse"
    );
    assert_eq!(vel.raw_articles_3d, Some(7));
    assert!(vel.distinct_publishers_3d.unwrap() >= 4);
    assert!(vel.percentile_90d.unwrap() >= 95.0);
    assert!(vel.poisson_tail_p.unwrap() <= 0.005);
    assert_eq!(
        vel.dominant_event_type.as_deref(),
        Some("unclassified_narrative")
    );
    assert_eq!(vel.catalyst_share_pct, Some(0.0));

    let chatter = compute_retail_chatter_stats(&[], &[], true);
    let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        news_velocity: Some(&vel),
        retail_chatter: Some(&chatter),
        ..EmpiricalFlagInputs::default()
    });
    assert!(flags.contains(&"news_volume_spike".to_string()));
    assert!(flags.contains(&"news_narrative_spike_no_catalyst".to_string()));

    assert_eq!(
        classify_headline_event_type("Acme Q4 earnings beat EPS estimates", "2026-12-04", &[]),
        "earnings_guidance"
    );
    assert_eq!(
        classify_headline_event_type(
            "DOJ launches antitrust investigation into Acme",
            "2026-12-04",
            &[]
        ),
        "regulatory_legal"
    );
    assert_eq!(
        classify_headline_event_type(
            "Acme founder and former CEO passes away at 89",
            "2026-12-04",
            &[]
        ),
        "executive_obituary_cultural"
    );
}

#[test]
fn wikipedia_obituary_spike_is_suppressed_without_financial_co_movement() {
    let rows: Vec<DailyMetricRow> = (0..45)
        .map(|i| DailyMetricRow {
            symbol: "OBIT".into(),
            trade_date: format!("2026-{:02}-{:02}", 10 + (i / 28), (i % 28) + 1),
            wiki_views: Some(if i >= 38 { 80_000 } else { 10_000 }),
            finra_short_vol: None,
            finra_total_vol: None,
            finra_short_ratio: None,
            updated_at: 0,
        })
        .collect();

    let mut wiki = compute_wiki_stats(&rows, Some("Obit_Corp".into()), "OBIT", "Obit Corp");
    assert!(wiki.percentile_90d.unwrap() >= 90.0);

    let now_ts = Utc
        .with_ymd_and_hms(2026, 12, 4, 12, 0, 0)
        .unwrap()
        .timestamp();
    let mw_json = r#"{
      "query": {
        "pages": [{
          "title": "Obit Corp",
          "categories": [{"title": "Category:American companies"}, {"title": "Category:2026 deaths"}],
          "revisions": [{
            "timestamp": "2026-12-03T10:00:00Z",
            "comment": "Updated after founder passed away yesterday",
            "tags": []
          }]
        }]
      }
    }"#;
    let audit =
        wikipedia::parse_wiki_spike_audit_json(mw_json, "OBIT", "Obit_Corp", now_ts).unwrap();
    assert!(audit.is_obituary_or_bio);

    apply_wiki_spike_filter(&mut wiki, Some(&audit), false);
    assert_eq!(
        wiki.spike_context,
        Some(WikiSpikeContext::ObituaryOrBiography)
    );

    let finra = compute_finra_short_stats(&[]);
    let ins = compute_insider_stats(&[], true, 0);
    let pm = compute_prediction_markets_stats(&[]);
    let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        wiki: Some(&wiki),
        finra: Some(&finra),
        insiders: Some(&ins),
        prediction_markets: Some(&pm),
        ..EmpiricalFlagInputs::default()
    });
    assert!(!flags.contains(&"wiki_attention_spike".to_string()));

    let mut wiki_fin = compute_wiki_stats(&rows, Some("Obit_Corp".into()), "OBIT", "Obit Corp");
    apply_wiki_spike_filter(&mut wiki_fin, Some(&audit), true);
    assert_eq!(
        wiki_fin.spike_context,
        Some(WikiSpikeContext::ConfirmedFinancial)
    );
    let flags_fin = evaluate_empirical_flags(&EmpiricalFlagInputs {
        wiki: Some(&wiki_fin),
        finra: Some(&finra),
        insiders: Some(&ins),
        prediction_markets: Some(&pm),
        ..EmpiricalFlagInputs::default()
    });
    assert!(flags_fin.contains(&"wiki_attention_spike".to_string()));

    // Mismatched audit slug from an older Wikipedia page must be ignored.
    let mut wiki_new_slug =
        compute_wiki_stats(&rows, Some("Obit_Industries".into()), "OBIT", "Obit Corp");
    apply_wiki_spike_filter(&mut wiki_new_slug, Some(&audit), true);
    assert_eq!(wiki_new_slug.status, MetricStatus::Ok);
    assert_eq!(
        wiki_new_slug.spike_context,
        Some(WikiSpikeContext::ConfirmedFinancial)
    );
}

#[test]
fn wiki_ratio_trigger_and_suppression_match_the_documented_threshold() {
    let rows = synthetic_daily_rows(60);
    let mut wiki = compute_wiki_stats(&rows, Some("Nvidia".into()), "NVDA", "Nvidia");
    wiki.percentile_90d = Some(50.0);
    wiki.ratio_7d_to_90d_median = Some(1.75);
    wiki.spike_context = Some(WikiSpikeContext::ConfirmedFinancial);
    let finra = compute_finra_short_stats(&[]);
    let insiders = compute_insider_stats(&[], true, 0);
    let markets = compute_prediction_markets_stats(&[]);

    let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        wiki: Some(&wiki),
        finra: Some(&finra),
        insiders: Some(&insiders),
        prediction_markets: Some(&markets),
        ..EmpiricalFlagInputs::default()
    });
    assert!(flags.contains(&"wiki_attention_spike".to_string()));

    wiki.spike_context = Some(WikiSpikeContext::ObituaryOrBiography);
    let suppressed = evaluate_empirical_flags(&EmpiricalFlagInputs {
        wiki: Some(&wiki),
        finra: Some(&finra),
        insiders: Some(&insiders),
        prediction_markets: Some(&markets),
        ..EmpiricalFlagInputs::default()
    });
    assert!(!suppressed.contains(&"wiki_attention_spike".to_string()));
}

#[test]
fn dated_rolling_windows_reject_missing_latest_periods() {
    let anchor = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
    let mut rows: Vec<DailyMetricRow> = (0..29)
        .map(|i| DailyMetricRow {
            symbol: "GAP".into(),
            trade_date: (anchor - Duration::days(59 - i))
                .format("%Y-%m-%d")
                .to_string(),
            wiki_views: Some(100),
            finra_short_vol: Some(40.0),
            finra_total_vol: Some(100.0),
            finra_short_ratio: Some(0.4),
            updated_at: 0,
        })
        .collect();
    rows.push(DailyMetricRow {
        trade_date: anchor.format("%Y-%m-%d").to_string(),
        wiki_views: Some(10_000),
        ..rows[0].clone()
    });

    let wiki = compute_wiki_stats(&rows, Some("Gap_Corp".into()), "GAP", "Gap Corp");
    assert_eq!(wiki.status, MetricStatus::Thin);
    assert_eq!(wiki.avg_7d_views_per_day, None);
    assert_eq!(wiki.percentile_90d, None);

    let finra = compute_finra_short_stats(&rows);
    assert_eq!(finra.status, MetricStatus::Thin);
    assert_eq!(finra.avg_10d_short_pct, None);
    assert_eq!(finra.percentile_90d, None);

    for row in rows.iter_mut().take(29) {
        row.wiki_views = Some(1);
    }
    let low_volume = compute_wiki_stats(&rows, Some("Gap_Corp".into()), "GAP", "Gap Corp");
    assert!(low_volume.slug_verified);
    assert_eq!(low_volume.status, MetricStatus::Thin);
    assert_eq!(low_volume.avg_7d_views_per_day, None);
}

#[test]
fn finra_calendar_handles_post_2027_holidays_and_eastern_dst() {
    for date in [
        (2028, 1, 17),
        (2028, 4, 14),
        (2028, 5, 29),
        (2028, 11, 23),
        (2032, 7, 5),
    ] {
        assert!(finra::is_us_market_holiday(
            NaiveDate::from_ymd_opt(date.0, date.1, date.2).unwrap()
        ));
    }
    assert!(!finra::is_us_market_holiday(
        NaiveDate::from_ymd_opt(2027, 12, 31).unwrap()
    ));

    // July is EDT (UTC-4): the 19:00 ET cutoff is 23:00 UTC.
    assert_eq!(
        finra::latest_expected_finra_trade_date(
            Utc.with_ymd_and_hms(2026, 7, 8, 22, 30, 0).unwrap()
        ),
        NaiveDate::from_ymd_opt(2026, 7, 7).unwrap()
    );
    assert_eq!(
        finra::latest_expected_finra_trade_date(
            Utc.with_ymd_and_hms(2026, 7, 8, 23, 30, 0).unwrap()
        ),
        NaiveDate::from_ymd_opt(2026, 7, 8).unwrap()
    );

    // December is EST (UTC-5): the same cutoff is midnight UTC the next day.
    assert_eq!(
        finra::latest_expected_finra_trade_date(
            Utc.with_ymd_and_hms(2026, 12, 4, 23, 30, 0).unwrap()
        ),
        NaiveDate::from_ymd_opt(2026, 12, 3).unwrap()
    );
    assert_eq!(
        finra::latest_expected_finra_trade_date(
            Utc.with_ymd_and_hms(2026, 12, 5, 0, 30, 0).unwrap()
        ),
        NaiveDate::from_ymd_opt(2026, 12, 4).unwrap()
    );
}

#[test]
fn finra_holiday_apewisdom_and_eps_revisions_work() {
    assert!(finra::is_us_market_holiday(
        NaiveDate::from_ymd_opt(2026, 11, 26).unwrap()
    ));
    assert!(!finra::is_us_market_holiday(
        NaiveDate::from_ymd_opt(2026, 11, 27).unwrap()
    ));
    let before_cutoff = Utc.with_ymd_and_hms(2026, 12, 4, 16, 0, 0).unwrap();
    assert_eq!(
        finra::latest_expected_finra_trade_date(before_cutoff),
        NaiveDate::from_ymd_opt(2026, 12, 3).unwrap()
    );

    let ape_json = r#"{"results":[
      {"rank":4,"ticker":"NVDA","mentions":"420","upvotes":"3100","rank_24h_ago":"19","mentions_24h_ago":"150"}
    ]}"#;
    let ape_rows = apewisdom::parse_apewisdom_json(ape_json, "2026-12-04", 1_796_300_000).unwrap();
    assert_eq!(ape_rows.len(), 1);
    assert_eq!(ape_rows[0].rank, Some(4));
    assert_eq!(ape_rows[0].mentions_24h, Some(420));
    let chatter = compute_retail_chatter_stats(&ape_rows, &[], true);
    assert_eq!(chatter.status, MetricStatus::Thin);
    assert_eq!(chatter.rank, Some(4));

    let snaps = vec![
        EpsEstimateSnapshotRecord {
            symbol: "QUAL".into(),
            target_period: "2027Q1".into(),
            captured_date: "2026-11-04".into(),
            eps_estimate: 2.00,
            revenue_est: None,
        },
        EpsEstimateSnapshotRecord {
            symbol: "QUAL".into(),
            target_period: "2027Q1".into(),
            captured_date: "2026-12-04".into(),
            eps_estimate: 2.12,
            revenue_est: None,
        },
    ];
    let rev = compute_eps_revision_stats(&snaps, Some("2027Q1"));
    assert_eq!(rev.status, MetricStatus::Ok);
    assert!((rev.rev_30d_pct.unwrap() - 6.0).abs() < 0.01);

    let near_zero_snaps = vec![
        EpsEstimateSnapshotRecord {
            symbol: "ZERO".into(),
            target_period: "2027Q1".into(),
            captured_date: "2026-11-04".into(),
            eps_estimate: 0.02,
            revenue_est: None,
        },
        EpsEstimateSnapshotRecord {
            symbol: "ZERO".into(),
            target_period: "2027Q1".into(),
            captured_date: "2026-12-04".into(),
            eps_estimate: 0.08,
            revenue_est: None,
        },
    ];
    let rev_z = compute_eps_revision_stats(&near_zero_snaps, Some("2027Q1"));
    assert!(rev_z.rev_30d_pct.is_none());
    assert_eq!(
        rev_z.confidence_flag.as_deref(),
        Some("near_zero_eps_denominator")
    );
}

#[tokio::test]
async fn hygiene_valuation_tables_and_issuer_replace_roundtrip() {
    let db = common::db().await;
    db.upsert_cached_ticker(&TickerMetadata {
        symbol: "BRK.B".into(),
        name: "Berkshire Hathaway".into(),
        cik: Some("0001067983".into()),
        wiki_slug: Some("Berkshire_Hathaway".into()),
        added_at: 1_796_000_000,
    })
    .await
    .unwrap();

    let poisoned = edgar::parse_form4_xml_strict(
        r"<ownershipDocument><reportingOwner><reportingOwnerId><rptOwnerName>BERKSHIRE</rptOwnerName></reportingOwnerId></reportingOwner><nonDerivativeTable><nonDerivativeTransaction><transactionDate><value>2026-11-20</value></transactionDate><transactionCoding><transactionCode>P</transactionCode></transactionCoding><transactionAmounts><transactionShares><value>100</value></transactionShares><transactionPricePerShare><value>50</value></transactionPricePerShare></transactionAmounts></nonDerivativeTransaction></nonDerivativeTable></ownershipDocument>",
        "acc_old",
        "BRK.B",
        None,
        "2026-11-21",
        false,
    )
    .transactions;
    db.replace_insider_transactions_for_symbol("BRK.B", "2026-09-01", &poisoned)
        .await
        .unwrap();
    assert_eq!(
        db.get_insider_transactions("BRK.B", "2026-09-01")
            .await
            .unwrap()
            .len(),
        1
    );

    db.replace_insider_transactions_for_symbol("BRK.B", "2026-09-01", &[])
        .await
        .unwrap();
    assert!(
        db.get_insider_transactions("BRK.B", "2026-09-01")
            .await
            .unwrap()
            .is_empty()
    );
}

#[test]
fn edgar_8k_strips_head_title_and_item_header_boilerplate() {
    let ex99 = r"<html><head><title>a8-kex991q4202609262026.htm</title></head><body>
      <p>Exhibit 99.1</p>
      <p>Apple Reports Fourth Quarter Record Revenue of $102 Billion</p>
      <p>CUPERTINO, California -- Today Apple announced results...</p>
    </body></html>";
    let headline = edgar::extract_exhibit_99_1_headline(ex99).unwrap();
    assert!(!headline.contains(".htm"), "got {headline}");
    assert!(headline.contains("Apple Reports Fourth Quarter Record Revenue"));

    let primary_502 = r"<html><head><title>a8-k2026.htm</title></head><body>
      <p>Item 5.02 Departure of Directors or Certain Officers; Election of Directors; Appointment of Certain Officers.</p>
      <p>Departure of Directors or Certain Officers; Election of Directors; Appointment of Certain Officers.</p>
      <p>On November 12, 2026, Apple Inc. announced that Chief Operating Officer Jane Doe will retire effective January 2027.</p>
    </body></html>";
    let summary = edgar::extract_8k_one_line_summary(primary_502, &["5.02".into()]).unwrap();
    assert!(
        !summary.starts_with("Departure of Directors"),
        "got {summary}"
    );
    assert!(summary.contains("Jane Doe will retire"));
}

#[test]
fn finnhub_company_news_filters_off_topic_headlines() {
    let json = r#"[
      {"id": 1, "datetime": 1796000000, "headline": "Apple launches next-gen MacBook Pro with M5 chip", "source": "Reuters", "related": "AAPL", "url": "https://ex.com/1"},
      {"id": 2, "datetime": 1796000010, "headline": "Gold, Silver, Bitcoin Plunge After Fed Remarks", "source": "Yahoo", "related": "AAPL", "url": "https://ex.com/2"},
      {"id": 3, "datetime": 1796000020, "headline": "Anthropic hires IPO lawyers ahead of listing", "source": "Reuters", "related": "AAPL", "url": "https://ex.com/3"}
    ]"#;
    let rows =
        finnhub::parse_company_news_json_filtered(json, "AAPL", Some("Apple Inc."), 100).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(
        rows[0]
            .title_or_text
            .contains("Apple launches next-gen MacBook Pro")
    );
}

#[tokio::test]
async fn scan_watchlist_and_dossier_share_flags_prune_cache_and_reject_manifold() {
    let db = common::db().await;
    let cfg = AppConfig::default();
    let svc = CvcService::from_parts(cfg.clone(), db.clone(), SourceClients::new(&cfg).unwrap());

    assert!(
        svc.link_prediction_market_with_basis("AAPL", "bad id!", "bullish", LinkBasis::MacroProxy)
            .await
            .is_err()
    );
    assert!(
        svc.link_prediction_market_with_basis(
            "AAPL",
            "OAIAGI-26",
            "neutral",
            LinkBasis::MacroProxy
        )
        .await
        .is_err()
    );

    db.cache_put("expired:k", "old", 1).await.unwrap();
    db.cache_put("recent_exp:k", "grace", 1).await.unwrap();
    db.cache_put("active:k", "fresh", 3600).await.unwrap();
    db.with_conn(|c| {
        c.execute(
            "UPDATE raw_http_cache SET expires_at = fetched_at - 90000 WHERE cache_key = 'expired:k'",
            [],
        )?;
        c.execute(
            "UPDATE raw_http_cache SET expires_at = fetched_at - 10 WHERE cache_key = 'recent_exp:k'",
            [],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    let pruned = db.prune_expired_cache().await.unwrap();
    assert_eq!(pruned, 1);
    assert!(db.cache_get("recent_exp:k", true).await.unwrap().is_some());
    assert!(db.cache_get("active:k", false).await.unwrap().is_some());

    let ticker = db
        .watch_ticker(
            &TickerMetadata {
                symbol: "TEST".into(),
                name: "Test Corp".into(),
                cik: Some("0000000001".into()),
                wiki_slug: Some("Test_Corp".into()),
                added_at: 1_796_000_000,
            },
            "2026-12-01T00:00:00Z",
        )
        .await
        .unwrap();
    let fh_metric = r#"{
      "symbol": "TEST",
      "metric": {
        "peTTM": 10.0,
        "forwardPE": 9.0,
        "pbAnnual": 1.5,
        "operatingMarginTTM": 22.0,
        "marketCapitalization": 10000.0
      },
      "series": {
        "annual": {
          "pe": [
            {"period":"2026-12-31","v":10.0},
            {"period":"2025-12-31","v":18.0},
            {"period":"2024-12-31","v":19.0},
            {"period":"2023-12-31","v":20.0},
            {"period":"2022-12-31","v":21.0},
            {"period":"2021-12-31","v":22.0}
          ]
        }
      }
    }"#;
    let val_rec = finnhub::parse_basic_financials_json(fh_metric, "TEST")
        .unwrap()
        .unwrap();
    db.upsert_company_valuation(&val_rec).await.unwrap();
    db.upsert_earnings_records(&[crowd_vs_cash::db::repo::EarningsRecord {
        symbol: "TEST".into(),
        period: "2026-12-20".into(),
        record_type: "upcoming".into(),
        quarter: Some(4),
        year: Some(2026),
        actual_eps: None,
        estimate_eps: Some(2.20),
        surprise: None,
        surprise_pct: None,
        revenue_estimate: None,
        revenue_actual: None,
        hour: Some("amc".into()),
        updated_at: 1_796_000_000,
    }])
    .await
    .unwrap();
    let now_dt = Utc::now().date_naive();
    let snaps: Vec<EpsEstimateSnapshotRecord> = [(45i64, 2.00), (30, 2.05), (5, 2.15), (0, 2.20)]
        .into_iter()
        .map(|(days_ago, est)| EpsEstimateSnapshotRecord {
            symbol: "TEST".into(),
            target_period: "2026Q4".into(),
            captured_date: (now_dt - chrono::Duration::days(days_ago))
                .format("%Y-%m-%d")
                .to_string(),
            eps_estimate: est,
            revenue_est: None,
        })
        .collect();
    db.upsert_eps_estimate_snapshots(&snaps).await.unwrap();

    let scan = svc.scan_watchlist("flag_count", 10).await.unwrap();
    let dossier = svc
        .build_ticker_dossier(&ticker, false, vec![])
        .await
        .unwrap();
    assert_eq!(scan.len(), 1);
    assert_eq!(scan[0].empirical_flags, dossier.empirical_flags);
    assert!(
        dossier
            .empirical_flags
            .contains(&crowd_vs_cash::stats::EmpiricalFlag::ValuationDislocationPositiveRevisions)
    );
}

#[tokio::test]
async fn scan_watchlist_omits_insider_totals_when_metrics_are_missing() {
    let db = common::db().await;
    let cfg = AppConfig {
        db_path: "/home/audit-username/private/data.db".into(),
        ..AppConfig::default()
    };
    let svc = CvcService::from_parts(cfg.clone(), db.clone(), SourceClients::new(&cfg).unwrap());
    db.watch_ticker(
        &TickerMetadata {
            symbol: "MISSING".into(),
            name: "Missing CIK".into(),
            cik: None,
            wiki_slug: Some("Missing_CIK".into()),
            added_at: 1_796_000_000,
        },
        "2026-12-01T00:00:00Z",
    )
    .await
    .unwrap();

    let rows = svc.scan_watchlist("flag_count", 10).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].insider_discretionary_buys_usd_90d.is_none());
    assert!(rows[0].insider_other_sells_usd_90d.is_none());
    assert!(rows[0].insider_10b5_1_sells_usd_90d.is_none());

    let status = svc.sync_and_status(None, true).await.unwrap();
    assert_eq!(status.db_path, "data.db");
    assert!(!status.db_path.contains("audit-username"));
}

#[test]
fn obituary_headlines_share_class_mismatch_and_mixed_valuation_quintiles_are_caught() {
    // 1. Obituary/tribute headline without explicit CEO/Chairman title classifies properly
    assert_eq!(
        classify_headline_event_type(
            "Bill Gates and Michael Burry pay tribute to Warren Buffett following his passing at 96",
            "2026-12-04",
            &[]
        ),
        "executive_obituary_cultural"
    );

    // 2. Finnhub Class A 52w range vs Class B quote triggers share_class_or_adr_mismatch
    let brk_metric = r#"{
      "symbol": "BRK-B",
      "metric": {
        "peTTM": 15.79,
        "pbAnnual": 1.60,
        "52WeekHigh": 894950.0,
        "52WeekLow": 698000.0,
        "marketCapitalization": 1217000.0
      },
      "series": {
        "annual": {
          "pe": [
            {"period":"2025-12-31","v":24.0},
            {"period":"2024-12-31","v":22.0},
            {"period":"2023-12-31","v":20.0},
            {"period":"2022-12-31","v":19.0}
          ],
          "pb": [
            {"period":"2025-12-31","v":1.30},
            {"period":"2024-12-31","v":1.35},
            {"period":"2023-12-31","v":1.40},
            {"period":"2022-12-31","v":1.44}
          ]
        }
      }
    }"#;
    let val_cache = finnhub::parse_basic_financials_json(brk_metric, "BRK-B")
        .unwrap()
        .unwrap();
    let quote = MarketQuoteRecord {
        symbol: "BRK-B".into(),
        source: "finnhub".into(),
        price: 574.46,
        change: Some(-1.5),
        change_pct: Some(-0.26),
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(1_796_300_000),
        updated_at: 1_796_300_000,
    };
    let val = compute_valuation_stats(Some(&quote), Some(&val_cache), &[]);
    assert_eq!(
        val.confidence_flag.as_deref(),
        Some("share_class_or_adr_mismatch")
    );
    assert!(val.reason.as_deref().unwrap_or("").contains("diverges >3x"));

    // 3. Mixed valuation quintiles (cheap P/E <= 20th pctl AND rich P/B >= 80th pctl) emit
    // multiple-specific flags rather than ambiguous generic valuation flags.
    let vel = compute_news_velocity_stats(
        &[],
        "rss_local",
        "BRK-B",
        "Berkshire",
        &[],
        1_796_300_000,
        None,
    );
    let chatter = compute_retail_chatter_stats(&[], &[], true);
    let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        news_velocity: Some(&vel),
        retail_chatter: Some(&chatter),
        valuation: Some(&val),
        ..EmpiricalFlagInputs::default()
    });
    assert!(flags.contains(&"valuation_pe_bottom_quintile_5y".to_string()));
    assert!(flags.contains(&"valuation_pb_top_quintile_5y".to_string()));
    assert!(!flags.contains(&"valuation_bottom_quintile_5y".to_string()));
    assert!(!flags.contains(&"valuation_top_quintile_5y".to_string()));
}

#[tokio::test]
async fn dossier_same_day_reruns_upsert_one_row_and_use_a_strictly_previous_baseline() {
    let db = common::db().await;
    // Round-trip coverage migrated from the deleted sqlite_migrations_snapshot_diff test.
    let roundtrip_rec = TickerRecord {
        symbol: "NVDA".into(),
        name: "Nvidia".into(),
        cik: Some("0001045810".into()),
        wiki_slug: Some("Nvidia".into()),
        added_at: 1_796_000_000,
        watched_at: None,
    };
    db.upsert_cached_ticker(&roundtrip_rec.metadata())
        .await
        .unwrap();
    let fetched = db.get_ticker("NVDA").await.unwrap().unwrap();
    assert_eq!(fetched.cik.as_deref(), Some("0001045810"));
    db.cache_put("k1", "{\"ok\":true}", 3600).await.unwrap();
    let hit = db.cache_get("k1", false).await.unwrap().unwrap();
    assert_eq!(hit.body_text, "{\"ok\":true}");

    let rec = TickerRecord {
        symbol: "ACME".into(),
        name: "Acme Corp".into(),
        cik: None,
        wiki_slug: Some("Acme_Corp".into()),
        added_at: 1_796_000_000,
        watched_at: None,
    };
    db.upsert_cached_ticker(&rec.metadata()).await.unwrap();
    let svc = common::svc_with_db(db.clone());

    let d1 = svc.build_ticker_dossier(&rec, false, vec![]).await.unwrap();
    assert_eq!(d1.schema, TICKER_DOSSIER_SCHEMA);
    assert_eq!(d1.prediction_markets.status, MetricStatus::Missing);
    assert!(d1.prediction_markets.contracts.is_none());
    let json1 = serde_json::to_string(&d1).unwrap();
    let untrusted_pos = json1.rfind("\"untrusted_text\":").unwrap();
    let source_err_pos = json1.rfind("\"source_errors\":").unwrap();
    assert!(
        untrusted_pos > source_err_pos,
        "untrusted_text must be serialized last in TickerDossier"
    );
    assert!(!json1.contains("\"cik\":null"));
    assert!(!json1.contains("\"changes_since_last_scan\":null"));
    assert!(!json1.contains("\"avg_10d_short_pct\":null"));
    let parsed: TickerDossier = serde_json::from_str(&json1).unwrap();
    assert_eq!(parsed.symbol, "ACME");

    let d2 = svc.build_ticker_dossier(&rec, false, vec![]).await.unwrap();
    assert!(d2.changes_since_last_scan.is_none());
    let snap_count: i64 = db
        .with_conn(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM ticker_snapshots WHERE symbol = 'ACME'",
                [],
                |r| r.get(0),
            )
        })
        .await
        .unwrap();
    assert_eq!(
        snap_count, 1,
        "same-day reruns must upsert rather than append duplicate daily rows"
    );

    let current_record = db.get_latest_snapshot("ACME").await.unwrap().unwrap();
    let current = TickerSnapshot::from_record(current_record).unwrap();
    let previous_date = (NaiveDate::parse_from_str(&current.snapshot_date, "%Y-%m-%d").unwrap()
        - Duration::days(1))
    .format("%Y-%m-%d")
    .to_string();
    let previous = TickerSnapshot::new(
        "ACME".into(),
        previous_date,
        "2026-01-01T00:00:00Z".into(),
        Default::default(),
        SnapshotMetrics::default(),
    );
    db.upsert_snapshot(&previous.to_record()).await.unwrap();

    let d3 = svc.build_ticker_dossier(&rec, false, vec![]).await.unwrap();
    assert_eq!(
        d3.changes_since_last_scan.as_ref().unwrap().severity,
        DiffSeverity::Unchanged
    );
    let d4 = svc.build_ticker_dossier(&rec, false, vec![]).await.unwrap();
    assert_eq!(
        d4.changes_since_last_scan
            .as_ref()
            .unwrap()
            .previous_snapshot_date,
        previous.snapshot_date
    );
    let snap_count: i64 = db
        .with_conn(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM ticker_snapshots WHERE symbol = 'ACME'",
                [],
                |r| r.get(0),
            )
        })
        .await
        .unwrap();
    assert_eq!(snap_count, 2);
}

#[test]
fn valuation_omits_ev_and_net_cash_when_xbrl_debt_is_missing() {
    let xbrl = r#"{
      "entityName": "NO DEBT TAG CORP",
      "facts": {
        "us-gaap": {
          "Revenues": {"units": {"USD": [
            {"start":"2026-01-01","end":"2026-12-31","val":10000000000,"fp":"FY","form":"10-K","filed":"2027-02-01"}
          ]}},
          "CashCashEquivalentsAndShortTermInvestments": {"units": {"USD": [
            {"end":"2026-12-31","val":37000000000,"fp":"FY","form":"10-K","filed":"2027-02-01"}
          ]}},
          "StockholdersEquity": {"units": {"USD": [
            {"end":"2026-12-31","val":60000000000,"fp":"FY","form":"10-K","filed":"2027-02-01"}
          ]}}
        }
      }
    }"#;
    let rows = edgar::parse_xbrl_company_facts_json(xbrl, "NODEBT").unwrap();
    let fh_metric = r#"{
      "symbol": "NODEBT",
      "metric": {
        "peTTM": 18.0,
        "evEbitdaTTM": 21.5,
        "marketCapitalization": 335000.0
      }
    }"#;
    let val_cache = finnhub::parse_basic_financials_json(fh_metric, "NODEBT")
        .unwrap()
        .unwrap();
    let val = compute_valuation_stats(None, Some(&val_cache), &rows);
    assert!(
        val.enterprise_value_usd.is_none(),
        "missing XBRL total_debt must never fabricate EV = MCap - Cash"
    );
    assert!(
        val.net_cash_pct_mcap.is_none(),
        "missing XBRL total_debt must never fabricate positive net_cash_pct_mcap"
    );
    assert_eq!(
        val.ev_ebitda, None,
        "missing XBRL total_debt must suppress EV/EBITDA rather than falling back to Finnhub"
    );
    assert!(
        val.suppressed_multiples
            .iter()
            .any(|s| s.metric == "ev_ebitda"),
        "missing XBRL debt must record ev_ebitda suppression: {:?}",
        val.suppressed_multiples
    );
    assert!(
        val.reason
            .as_deref()
            .unwrap_or("")
            .contains("total debt unavailable in SEC XBRL")
    );
}

#[test]
fn retail_chatter_zero_day_fill_unbiases_percentile_and_clears_stale_spikes() {
    let base_date = NaiveDate::from_ymd_opt(2026, 11, 6).unwrap();
    let sync_dates_30: Vec<String> = (0..30)
        .map(|i| {
            (base_date + chrono::Duration::days(i))
                .format("%Y-%m-%d")
                .to_string()
        })
        .collect();

    // Ticker appeared in ApeWisdom top-200 on 5 of 30 synced days, spiking on day 30
    let spike_rows = vec![
        crowd_vs_cash::db::repo::RetailChatterRecord {
            symbol: "ORCL".into(),
            trade_date: sync_dates_30[5].clone(),
            source: "apewisdom".into(),
            rank: Some(150),
            rank_24h_ago: Some(160),
            mentions_24h: Some(2),
            mentions_24h_ago: Some(1),
            upvotes_24h: Some(5),
            updated_at: 0,
        },
        crowd_vs_cash::db::repo::RetailChatterRecord {
            symbol: "ORCL".into(),
            trade_date: sync_dates_30[12].clone(),
            source: "apewisdom".into(),
            rank: Some(140),
            rank_24h_ago: Some(155),
            mentions_24h: Some(3),
            mentions_24h_ago: Some(2),
            upvotes_24h: Some(7),
            updated_at: 0,
        },
        crowd_vs_cash::db::repo::RetailChatterRecord {
            symbol: "ORCL".into(),
            trade_date: sync_dates_30[20].clone(),
            source: "apewisdom".into(),
            rank: Some(120),
            rank_24h_ago: Some(150),
            mentions_24h: Some(4),
            mentions_24h_ago: Some(2),
            upvotes_24h: Some(10),
            updated_at: 0,
        },
        crowd_vs_cash::db::repo::RetailChatterRecord {
            symbol: "ORCL".into(),
            trade_date: sync_dates_30[28].clone(),
            source: "apewisdom".into(),
            rank: Some(84),
            rank_24h_ago: Some(180),
            mentions_24h: Some(5),
            mentions_24h_ago: Some(1),
            upvotes_24h: Some(12),
            updated_at: 0,
        },
        crowd_vs_cash::db::repo::RetailChatterRecord {
            symbol: "ORCL".into(),
            trade_date: sync_dates_30[29].clone(),
            source: "apewisdom".into(),
            rank: Some(9),
            rank_24h_ago: Some(84),
            mentions_24h: Some(59),
            mentions_24h_ago: Some(5),
            upvotes_24h: Some(125),
            updated_at: 0,
        },
    ];

    let st_spike = compute_retail_chatter_stats(&spike_rows, &sync_dates_30, true);
    assert_eq!(st_spike.status, MetricStatus::Ok);
    assert_eq!(st_spike.sample_days, 30);
    assert_eq!(st_spike.rank, Some(9));
    assert!(st_spike.percentile_90d.unwrap() >= 95.0);
    assert!(st_spike.reason.is_none());

    let vel =
        compute_news_velocity_stats(&[], "rss_local", "ORCL", "Oracle", &[], 1_796_400_000, None);
    let flags_spike = evaluate_empirical_flags(&EmpiricalFlagInputs {
        news_velocity: Some(&vel),
        retail_chatter: Some(&st_spike),
        ..EmpiricalFlagInputs::default()
    });
    assert!(flags_spike.contains(&"retail_chatter_spike".to_string()));

    // Next day (day 31): ApeWisdom synced globally, ORCL dropped out of top-200
    let mut sync_dates_31 = sync_dates_30;
    let day31 = (base_date + chrono::Duration::days(30))
        .format("%Y-%m-%d")
        .to_string();
    sync_dates_31.push(day31.clone());

    let st_quiet = compute_retail_chatter_stats(&spike_rows, &sync_dates_31, true);
    assert_eq!(st_quiet.status, MetricStatus::Ok);
    assert_eq!(st_quiet.sample_days, 31);
    assert_eq!(st_quiet.as_of.as_deref(), Some(day31.as_str()));
    assert_eq!(st_quiet.rank, None);
    assert_eq!(st_quiet.mentions_24h, Some(0));
    assert!(st_quiet.percentile_90d.unwrap() < 60.0);

    let flags_quiet = evaluate_empirical_flags(&EmpiricalFlagInputs {
        news_velocity: Some(&vel),
        retail_chatter: Some(&st_quiet),
        ..EmpiricalFlagInputs::default()
    });
    assert!(
        !flags_quiet.contains(&"retail_chatter_spike".to_string()),
        "stale spike must clear once ticker leaves ApeWisdom top-200"
    );
}

#[tokio::test]
async fn eps_revisions_23d_guard_and_watchlist_free_global_snapshots() {
    // 18-day span falls below 23d match window for 30d±7d -> must stay Thin (not Ok with null deltas)
    let snaps_18d = vec![
        EpsEstimateSnapshotRecord {
            symbol: "ORCL".into(),
            target_period: "2027Q3".into(),
            captured_date: "2026-12-05".into(),
            eps_estimate: 2.00,
            revenue_est: None,
        },
        EpsEstimateSnapshotRecord {
            symbol: "ORCL".into(),
            target_period: "2027Q3".into(),
            captured_date: "2026-12-23".into(),
            eps_estimate: 2.08,
            revenue_est: None,
        },
    ];
    let rev_18 = compute_eps_revision_stats(&snaps_18d, Some("2027Q3"));
    assert_eq!(rev_18.status, MetricStatus::Thin);
    assert!(rev_18.rev_30d_pct.is_none());

    // 23-day span matches 30d±7d -> flips to Ok with real rev_30d_pct
    let snaps_23d = vec![
        EpsEstimateSnapshotRecord {
            symbol: "ORCL".into(),
            target_period: "2027Q3".into(),
            captured_date: "2026-12-05".into(),
            eps_estimate: 2.00,
            revenue_est: None,
        },
        EpsEstimateSnapshotRecord {
            symbol: "ORCL".into(),
            target_period: "2027Q3".into(),
            captured_date: "2026-12-28".into(),
            eps_estimate: 2.10,
            revenue_est: None,
        },
    ];
    let rev_23 = compute_eps_revision_stats(&snaps_23d, Some("2027Q3"));
    assert_eq!(rev_23.status, MetricStatus::Ok);
    assert!((rev_23.rev_30d_pct.unwrap() - 5.0).abs() < 0.01);

    // Watchlist-free global EPS snapshots & sync-date queries + pruning
    let db = common::db().await;
    let user_ver: i64 = db
        .with_conn(|c| c.pragma_query_value(None, "user_version", |r| r.get(0)))
        .await
        .unwrap();
    assert_eq!(user_ver, 10, "Db::open must migrate to latest schema v10");

    // Must succeed WITHOUT inserting ORCL into `tickers`
    db.upsert_eps_estimate_snapshots(&[
        EpsEstimateSnapshotRecord {
            symbol: "ORCL".into(),
            target_period: "2027Q3".into(),
            captured_date: "2026-07-01".into(),
            eps_estimate: 1.90,
            revenue_est: None,
        },
        EpsEstimateSnapshotRecord {
            symbol: "ORCL".into(),
            target_period: "2027Q3".into(),
            captured_date: "2026-12-05".into(),
            eps_estimate: 2.0664,
            revenue_est: Some(23_817_327_124.0),
        },
    ])
    .await
    .unwrap();

    let pruned = db.prune_old_eps_snapshots("2026-08-07").await.unwrap();
    assert_eq!(pruned, 1);
    let kept = db
        .get_eps_estimate_snapshots("ORCL", "2027Q3")
        .await
        .unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].captured_date, "2026-12-05");

    db.upsert_retail_chatter_daily(&[
        crowd_vs_cash::db::repo::RetailChatterRecord {
            symbol: "NVDA".into(),
            trade_date: "2026-12-04".into(),
            source: "apewisdom".into(),
            rank: Some(1),
            rank_24h_ago: Some(2),
            mentions_24h: Some(300),
            mentions_24h_ago: Some(250),
            upvotes_24h: Some(900),
            updated_at: 0,
        },
        crowd_vs_cash::db::repo::RetailChatterRecord {
            symbol: "ORCL".into(),
            trade_date: "2026-12-05".into(),
            source: "apewisdom".into(),
            rank: Some(9),
            rank_24h_ago: Some(84),
            mentions_24h: Some(59),
            mentions_24h_ago: Some(5),
            upvotes_24h: Some(125),
            updated_at: 0,
        },
    ])
    .await
    .unwrap();
    let sync_dates = db
        .get_retail_chatter_sync_dates("apewisdom", "2026-11-01")
        .await
        .unwrap();
    assert_eq!(
        sync_dates,
        vec!["2026-12-04".to_string(), "2026-12-05".to_string()]
    );
}

#[test]
fn rolling_average_percentiles_ignore_raw_single_day_spike_rank() {
    let start = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
    let rows: Vec<DailyMetricRow> = (0..45)
        .map(|i| {
            let wiki_views = if i >= 38 {
                1_000
            } else if i < 30 && i % 8 == 0 {
                5_000
            } else {
                100
            };
            let short_ratio = if i >= 35 {
                0.20
            } else if i < 25 && i % 10 == 0 {
                0.80
            } else {
                0.10
            };
            DailyMetricRow {
                symbol: "NVDA".into(),
                trade_date: (start + Duration::days(i)).format("%Y-%m-%d").to_string(),
                wiki_views: Some(wiki_views),
                finra_short_vol: Some(short_ratio * 1_000_000.0),
                finra_total_vol: Some(1_000_000.0),
                finra_short_ratio: Some(short_ratio),
                updated_at: 0,
            }
        })
        .collect();

    let raw_wiki: Vec<f64> = rows
        .iter()
        .filter_map(|r| r.wiki_views.map(|v| v as f64))
        .collect();
    let raw_finra: Vec<f64> = rows.iter().filter_map(|r| r.finra_short_ratio).collect();
    assert!(empirical_percentile(&raw_wiki, 1_000.0).unwrap() < 90.0);
    assert!(empirical_percentile(&raw_finra, 0.20).unwrap() < 90.0);

    let wiki = compute_wiki_stats(&rows, Some("Nvidia".into()), "NVDA", "Nvidia");
    let finra = compute_finra_short_stats(&rows);
    assert!(wiki.percentile_90d.unwrap() >= 90.0);
    assert!(finra.percentile_90d.unwrap() >= 90.0);
}

#[test]
fn diluted_share_yoy_matches_fiscal_quarter_and_falls_back_to_annuals() {
    let mut rows = vec![
        xbrl_row("2026-09-30", "Q3"),
        xbrl_row("2026-06-30", "Q2"),
        xbrl_row("2026-03-31", "Q1"),
        xbrl_row("2025-09-30", "Q3"),
        xbrl_row("2025-06-30", "Q2"),
    ];
    rows[0].diluted_shares = Some(110.0);
    rows[1].diluted_shares = Some(105.0);
    rows[2].diluted_shares = Some(100.0);
    rows[3].diluted_shares = Some(100.0);
    rows[4].diluted_shares = Some(200.0);

    let stats = compute_valuation_stats(None, None, &rows);
    assert_eq!(stats.net_diluted_share_chg_yoy_pct, Some(10.0));

    let mut annual = vec![xbrl_row("2026-12-31", "FY"), xbrl_row("2025-12-31", "FY")];
    annual[0].diluted_shares = Some(120.0);
    annual[1].diluted_shares = Some(100.0);
    let annual_stats = compute_valuation_stats(None, None, &annual);
    assert_eq!(annual_stats.net_diluted_share_chg_yoy_pct, Some(20.0));
}

#[test]
fn fiscal_yoy_matching_handles_new_year_shifts_for_shares_and_revenue() {
    let mut rows = vec![xbrl_row("2026-01-03", "Q4"), xbrl_row("2024-12-28", "Q4")];
    rows[0].diluted_shares = Some(110.0);
    rows[0].revenue_usd = Some(110.0);
    rows[1].diluted_shares = Some(100.0);
    rows[1].revenue_usd = Some(100.0);

    let valuation = compute_valuation_stats(None, None, &rows);
    assert_eq!(valuation.net_diluted_share_chg_yoy_pct, Some(10.0));
    assert_eq!(
        crowd_vs_cash::stats::compute_sec_fundamentals_stats(&rows).yoy_revenue_growth_pct,
        Some(10.0)
    );

    let mut annual = vec![xbrl_row("2026-01-03", "FY"), xbrl_row("2024-12-28", "FY")];
    annual[0].diluted_shares = Some(120.0);
    annual[1].diluted_shares = Some(100.0);
    assert_eq!(
        compute_valuation_stats(None, None, &annual).net_diluted_share_chg_yoy_pct,
        Some(20.0)
    );

    rows[1].fiscal_period = "Q3".into();
    assert_eq!(
        compute_valuation_stats(None, None, &rows).net_diluted_share_chg_yoy_pct,
        None
    );
}

#[test]
fn ttm_sum_prefers_newer_fy_when_q4_is_missing() {
    let mut rows = vec![
        xbrl_row("2026-12-31", "FY"),
        xbrl_row("2026-09-30", "Q3"),
        xbrl_row("2026-06-30", "Q2"),
        xbrl_row("2026-03-31", "Q1"),
        xbrl_row("2025-09-30", "Q3"),
    ];
    rows[0].revenue_usd = Some(400.0);
    rows[0].operating_income_usd = Some(100.0);
    for (i, (revenue, operating_income)) in [(30.0, 3.0), (20.0, 2.0), (10.0, 1.0), (300.0, 30.0)]
        .into_iter()
        .enumerate()
    {
        rows[i + 1].revenue_usd = Some(revenue);
        rows[i + 1].operating_income_usd = Some(operating_income);
    }

    let stats = compute_valuation_stats(None, None, &rows);
    assert_eq!(stats.operating_margin_ttm_pct, Some(25.0));

    rows[0].period_end = "2024-12-31".into();
    let stale_annual = compute_valuation_stats(None, None, &rows);
    assert_eq!(stale_annual.operating_margin_ttm_pct, None);
}

#[test]
fn ttm_sum_uses_four_consecutive_quarters_over_older_fy() {
    let mut rows = vec![
        xbrl_row("2026-09-30", "Q3"),
        xbrl_row("2026-06-30", "Q2"),
        xbrl_row("2026-03-31", "Q1"),
        xbrl_row("2025-12-31", "FY"),
        xbrl_row("2025-12-31", "Q4"),
    ];
    for row in &mut rows {
        if row.fiscal_period == "FY" {
            row.revenue_usd = Some(1_000.0);
            row.operating_income_usd = Some(100.0);
        } else {
            row.revenue_usd = Some(100.0);
            row.operating_income_usd = Some(50.0);
        }
    }

    // Q4'25 + Q1..Q3'26 (50% margin) must win over the older FY2025 (10% margin).
    let stats = compute_valuation_stats(None, None, &rows);
    assert_eq!(stats.operating_margin_ttm_pct, Some(50.0));

    // A gap in the quarterly chain (missing Q1) must not be summed; fall back to the recent FY.
    rows.retain(|r| r.fiscal_period != "Q1");
    let gapped = compute_valuation_stats(None, None, &rows);
    assert_eq!(gapped.operating_margin_ttm_pct, Some(10.0));
}

#[test]
fn valuation_5y_percentile_rejects_quarter_invalid_history() {
    let today = Utc::now().date_naive();
    let corrupt_points: Vec<serde_json::Value> = (0..8u32)
        .map(|i| {
            serde_json::json!({
                "period": today.checked_sub_months(Months::new(i * 6)).unwrap().format("%Y-%m-%d").to_string(),
                "v": if i < 2 { 0.0 } else { 10.0 + f64::from(i) }
            })
        })
        .collect();
    let corrupt_body = serde_json::json!({
        "metric": {"peTTM": 15.0},
        "series": {"annual": {"pe": corrupt_points}}
    })
    .to_string();
    let corrupt_cache = finnhub::parse_basic_financials_json(&corrupt_body, "TEST")
        .unwrap()
        .unwrap();
    let stats = compute_valuation_stats(None, Some(&corrupt_cache), &[]);
    assert_eq!(stats.pe_ttm, Some(15.0));
    assert_eq!(stats.pe_ttm_5y_median, None);
    assert_eq!(stats.pe_ttm_5y_pctl, None);

    // Valid negative multiples (< -0.5x) represent negative earnings yields (1/v < 0)
    // and are ordered continuously via earnings yield rather than discarded.
    let neg_points: Vec<serde_json::Value> = (0..8u32)
        .map(|i| {
            serde_json::json!({
                "period": today.checked_sub_months(Months::new(i * 6)).unwrap().format("%Y-%m-%d").to_string(),
                "v": if i < 2 { -10.0 } else { 10.0 + f64::from(i) }
            })
        })
        .collect();
    let neg_body = serde_json::json!({
        "metric": {"peTTM": 15.0},
        "series": {"annual": {"pe": neg_points}}
    })
    .to_string();
    let neg_cache = finnhub::parse_basic_financials_json(&neg_body, "TEST")
        .unwrap()
        .unwrap();
    let neg_stats = compute_valuation_stats(None, Some(&neg_cache), &[]);
    assert_eq!(neg_stats.pe_ttm_5y_median, Some(14.5));
    assert!(neg_stats.pe_ttm_5y_pctl.is_some());
}

#[test]
fn valuation_percentiles_enforce_single_basis_parity_with_displayed_xbrl() {
    let body = serde_json::json!({
        "metric": {
            "marketCapitalization": 1000.0,
            "pbAnnual": 40.0,
            "currentEv/ebitdaTTM": 40.0
        },
        "series": {"annual": {
            "pb": [
                {"period":"2025-12-31","v":10.0},
                {"period":"2024-12-31","v":20.0},
                {"period":"2023-12-31","v":30.0},
                {"period":"2022-12-31","v":40.0}
            ],
            "evEbitda": [
                {"period":"2025-12-31","v":10.0},
                {"period":"2024-12-31","v":20.0},
                {"period":"2023-12-31","v":30.0},
                {"period":"2022-12-31","v":40.0}
            ]
        }}
    })
    .to_string();
    let mut cache = finnhub::parse_basic_financials_json(&body, "TEST")
        .unwrap()
        .unwrap();
    let mut row = xbrl_row("2025-12-31", "FY");
    row.equity_usd = Some(100_000_000.0);
    row.total_debt_usd = Some(0.0);
    row.cash_st_inv_usd = Some(0.0);
    row.operating_income_usd = Some(80_000_000.0);
    row.da_usd = Some(20_000_000.0);

    // Displayed XBRL multiples (10.0x) diverge >10% from Finnhub basis (40.0x):
    // percentiles must be suppressed rather than evaluated on a mismatched denominator.
    let divergent = compute_valuation_stats(None, Some(&cache), &[row.clone()]);
    assert_eq!(divergent.pb, Some(10.0));
    assert_eq!(divergent.pb_5y_pctl, None);
    assert_eq!(divergent.ev_ebitda, Some(10.0));
    assert_eq!(divergent.ev_ebitda_5y_pctl, None);

    // When vendor multiples align within 10% of displayed XBRL, yield percentiles compute on displayed value.
    cache.pb_annual = Some(10.2);
    cache.ev_to_ebitda_ttm = Some(10.2);
    let aligned = compute_valuation_stats(None, Some(&cache), &[row.clone()]);
    assert_eq!(aligned.pb, Some(10.0));
    assert_eq!(aligned.pb_5y_pctl, Some(12.5));
    assert_eq!(aligned.ev_ebitda, Some(10.0));
    assert_eq!(aligned.ev_ebitda_5y_pctl, Some(12.5));

    cache.pe_ttm = Some(15.0);
    row.equity_usd = Some(-100.0);
    let negative_equity = compute_valuation_stats(None, Some(&cache), &[row.clone()]);
    assert_eq!(negative_equity.pb, None);
    assert_eq!(negative_equity.pb_5y_pctl, None);
    assert_eq!(
        negative_equity.confidence_flag.as_deref(),
        Some("negative_book_equity")
    );

    row.equity_usd = Some(100_000_000.0);
    cache.pb_annual = None;
    cache.ev_to_ebitda_ttm = None;
    let without_current = compute_valuation_stats(None, Some(&cache), &[row]);
    assert_eq!(without_current.pb_5y_median, Some(25.0));
    assert_eq!(without_current.pb_5y_pctl, None);
    assert_eq!(without_current.ev_ebitda_5y_median, Some(25.0));
    assert_eq!(without_current.ev_ebitda_5y_pctl, None);
}

#[test]
fn syndicated_story_cluster_stays_anchored_to_first_article() {
    let now_ts = Utc
        .with_ymd_and_hms(2026, 12, 7, 0, 0, 0)
        .unwrap()
        .timestamp();
    let rows: Vec<TextEvidenceRecord> = (0..5)
        .map(|i| TextEvidenceRecord {
            id: format!("syndicated_{i}"),
            symbol: "ACME".into(),
            source: "finnhub".into(),
            published_at: now_ts - (4 - i64::from(i)) * 36 * 3_600,
            title_or_text: "Acme announces semiconductor partnership".into(),
            url: Some(format!("https://news.test/story?publisher={i}")),
        })
        .collect();

    let stats = compute_news_velocity_stats(&rows, "finnhub", "ACME", "Acme", &[], now_ts, None);
    assert_eq!(stats.as_of.as_deref(), Some("2026-12-01"));
    assert_eq!(stats.unique_clusters_3d, Some(0));
    assert_eq!(stats.raw_articles_3d, Some(0));
}

#[test]
fn current_news_spike_is_excluded_from_its_own_baseline() {
    let now_ts = Utc
        .with_ymd_and_hms(2026, 12, 4, 16, 0, 0)
        .unwrap()
        .timestamp();
    let mut rows = vec![TextEvidenceRecord {
        id: "baseline".into(),
        symbol: "ACME".into(),
        source: "finnhub".into(),
        published_at: now_ts - 35 * 86_400,
        title_or_text: "[Reuters] Acme historical routine update".into(),
        url: Some("https://news.test/baseline".into()),
    }];
    for i in 0..4 {
        rows.push(TextEvidenceRecord {
            id: format!("spike_{i}"),
            symbol: "ACME".into(),
            source: "finnhub".into(),
            published_at: now_ts - i * 60,
            title_or_text: format!(
                "[{}] Acme Zeta{i} Polaris{i}",
                if i % 2 == 0 { "Reuters" } else { "Bloomberg" }
            ),
            url: Some(format!("https://news.test/spike-{i}")),
        });
    }

    let stats = compute_news_velocity_stats(&rows, "finnhub", "ACME", "Acme", &[], now_ts, None);
    assert_eq!(stats.status, MetricStatus::Ok);
    assert_eq!(stats.unique_clusters_3d, Some(4));
    assert_eq!(stats.poisson_tail_p, Some(0.0));

    let chatter = compute_retail_chatter_stats(&[], &[], true);
    let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        news_velocity: Some(&stats),
        retail_chatter: Some(&chatter),
        ..EmpiricalFlagInputs::default()
    });
    assert!(flags.contains(&"news_volume_spike".to_string()));
}

#[test]
fn math_helpers_handle_tie_tolerance_nan_and_neg_zero() {
    assert_eq!(
        empirical_percentile(&[0.3, 0.4, 0.5], 0.1 + 0.2),
        Some(16.67)
    );
    assert_eq!(
        rolling_dated_means(
            &[
                ("2026-12-01", 1.0),
                ("2026-12-02", f64::NAN),
                ("2026-12-03", 3.0),
                ("2026-12-04", 5.0),
            ],
            2,
            3,
        ),
        vec![4.0]
    );
    assert!(round2(-0.001).is_sign_positive());
    assert!(round4(-0.00001).is_sign_positive());
}

#[test]
fn news_velocity_30d_guard_catalyst_ties_and_large_lambda_poisson() {
    let now_ts = Utc
        .with_ymd_and_hms(2026, 12, 4, 16, 0, 0)
        .unwrap()
        .timestamp();
    let mut rows: Vec<TextEvidenceRecord> = Vec::new();
    for d in [29_i64, 24, 18, 12, 6, 4] {
        rows.push(TextEvidenceRecord {
            id: format!("base_{d}"),
            symbol: "ACME".into(),
            source: "rss_local".into(),
            published_at: now_ts - d * 86_400,
            title_or_text: format!("[Reuters] Acme routine factory update #{d}"),
            url: None,
        });
    }
    rows.push(TextEvidenceRecord {
        id: "cat_1".into(),
        symbol: "ACME".into(),
        source: "rss_local".into(),
        published_at: now_ts - 3600,
        title_or_text: "[Reuters] Acme Q4 earnings beat guidance".into(),
        url: None,
    });
    rows.push(TextEvidenceRecord {
        id: "noise_1".into(),
        symbol: "ACME".into(),
        source: "rss_local".into(),
        published_at: now_ts - 1800,
        title_or_text: "[Bloomberg] Acme general market chatter today".into(),
        url: None,
    });

    let stats = compute_news_velocity_stats(&rows, "rss_local", "ACME", "Acme", &[], now_ts, None);
    assert_eq!(stats.status, MetricStatus::Ok);
    assert_eq!(stats.sample_days, 30);
    assert!(stats.median_90d_3d_clusters.is_some());
    assert!(stats.poisson_tail_p.is_some());
    assert_eq!(
        stats.dominant_event_type.as_deref(),
        Some("earnings_guidance")
    );

    // Day-1 rss_local fetch containing a 60d-old RSS article must stay Thin.
    let first_day_rows = vec![
        TextEvidenceRecord {
            id: "old_rss".into(),
            symbol: "QUIET".into(),
            source: "google_news".into(),
            published_at: now_ts - 60 * 86_400,
            title_or_text: "[Reuters] Quiet Corp routine note".into(),
            url: None,
        },
        TextEvidenceRecord {
            id: "today_1".into(),
            symbol: "QUIET".into(),
            source: "google_news".into(),
            published_at: now_ts - 3600,
            title_or_text: "[Reuters] Quiet Corp Alpha1".into(),
            url: None,
        },
        TextEvidenceRecord {
            id: "today_2".into(),
            symbol: "QUIET".into(),
            source: "google_news".into(),
            published_at: now_ts - 1800,
            title_or_text: "[Bloomberg] Quiet Corp Beta2".into(),
            url: None,
        },
        TextEvidenceRecord {
            id: "today_3".into(),
            symbol: "QUIET".into(),
            source: "google_news".into(),
            published_at: now_ts - 900,
            title_or_text: "[CNBC] Quiet Corp Gamma3".into(),
            url: None,
        },
        TextEvidenceRecord {
            id: "today_4".into(),
            symbol: "QUIET".into(),
            source: "google_news".into(),
            published_at: now_ts - 300,
            title_or_text: "[WSJ] Quiet Corp Delta4".into(),
            url: None,
        },
    ];
    let first_day = compute_news_velocity_stats(
        &first_day_rows,
        "rss_local",
        "QUIET",
        "Quiet Corp",
        &[],
        now_ts,
        Some(now_ts),
    );
    assert_eq!(first_day.status, MetricStatus::Thin);
    assert_eq!(first_day.sample_days, 1);
    assert!(first_day.percentile_90d.is_none());

    let p_large = poisson_upper_tail(800, 750.0);
    assert!(
        (0.01..0.10).contains(&p_large),
        "large-lambda poisson should not underflow to 1.0, got {p_large}"
    );
}

#[test]
fn valuation_rejects_mismatched_ttm_periods_and_negative_ebitda_fallback() {
    let make_row =
        |end: &str, fp: &str, opinc: Option<f64>, da: Option<f64>| SecXbrlQuarterRecord {
            symbol: "MISM".into(),
            period_end: end.into(),
            fiscal_period: fp.into(),
            form: if fp == "FY" {
                "10-K".into()
            } else {
                "10-Q".into()
            },
            revenue_usd: Some(1_000_000_000.0),
            eps_diluted: None,
            operating_income_usd: opinc,
            da_usd: da,
            net_income_usd: Some(100_000_000.0),
            ocf_usd: None,
            capex_usd: None,
            buybacks_usd: None,
            cash_st_inv_usd: Some(500_000_000.0),
            total_debt_usd: Some(500_000_000.0),
            equity_usd: Some(1_000_000_000.0),
            diluted_shares: Some(100_000_000.0),
            currency: Some("USD".into()),
            filed_date: Some("2026-05-01".into()),
            updated_at: 1_796_300_000,
            ..Default::default()
        };

    let mismatched_rows = vec![
        make_row("2026-03-31", "Q1", Some(100_000_000.0), None),
        make_row("2025-12-31", "Q4", Some(100_000_000.0), None),
        make_row("2025-12-31", "FY", None, Some(200_000_000.0)),
        make_row("2025-09-30", "Q3", Some(100_000_000.0), None),
        make_row("2025-06-30", "Q2", Some(100_000_000.0), None),
    ];
    let val_cache = CompanyValuationRecord {
        symbol: "MISM".into(),
        source: "finnhub".into(),
        currency: Some("USD".into()),
        finnhub_industry: Some("Technology".into()),
        market_cap_usd: Some(5_000_000_000.0),
        shares_outstanding: Some(100_000_000.0),
        pe_ttm: Some(15.0),
        forward_pe: None,
        pb_annual: Some(4.0),
        equity_p_fcf_ttm: None,
        ev_to_ebitda_ttm: Some(19.0),
        operating_margin_ttm_pct: None,
        week_52_high: None,
        week_52_low: None,
        series_json: Some(r#"{"ev_ebitda":[12.0,14.0,16.0,18.0]}"#.into()),
        updated_at: 1_796_300_000,
    };

    // Operating income TTM ends 2026-03-31 while D&A only ends 2025-12-31:
    // mismatched TTM windows must fall back safely rather than adding across quarters.
    let v_mismatch = compute_valuation_stats(None, Some(&val_cache), &mismatched_rows);
    assert_eq!(v_mismatch.ev_ebitda, Some(19.0));

    // When both XBRL opinc and D&A align at 2025-12-31 and yield negative EBITDA,
    // Finnhub ev_to_ebitda_ttm fallback and its 5y percentile must both be suppressed.
    let neg_ebitda_rows = vec![make_row(
        "2025-12-31",
        "FY",
        Some(-300_000_000.0),
        Some(50_000_000.0),
    )];
    let v_neg = compute_valuation_stats(None, Some(&val_cache), &neg_ebitda_rows);
    assert_eq!(v_neg.ev_ebitda, None);
    assert_eq!(v_neg.ev_ebitda_5y_pctl, None);
}

#[test]
fn cftc_analyst_and_earnings_date_and_empty_surprise_guards() {
    let base = NaiveDate::from_ymd_opt(2026, 6, 2).unwrap();
    let mut cot_rows: Vec<CftcCotRecord> = (0..26)
        .filter(|w| *w != 21) // skip the exact 4-weeks-ago slot
        .map(|w| CftcCotRecord {
            contract_code: "13874+".into(),
            report_date: (base + Duration::weeks(w)).format("%Y-%m-%d").to_string(),
            market_name: "E-MINI S&P 500".into(),
            open_interest: 2_000_000.0,
            noncomm_long: 300_000.0,
            noncomm_short: 250_000.0,
            noncomm_net: 50_000.0 + w as f64 * 1_000.0,
            comm_long: None,
            comm_short: None,
            updated_at: 1_796_300_000,
            ..Default::default()
        })
        .collect();
    // Nearest prior row around -28d is w=22 (-21d is within 28+/-7), so remove w=22 & w=20 too
    // to create a true missing-4w gap (only w=19 = -42d exists before w=23 = -14d).
    cot_rows
        .retain(|r| r.report_date != (base + Duration::weeks(22)).format("%Y-%m-%d").to_string());
    cot_rows
        .retain(|r| r.report_date != (base + Duration::weeks(20)).format("%Y-%m-%d").to_string());
    let cot = compute_cftc_cot_stats(&cot_rows, "13874+", "E-MINI S&P 500");
    assert_eq!(cot.noncomm_net_4w_change_contracts, None);

    let recs = vec![
        AnalystRecommendationRecord {
            symbol: "ACME".into(),
            period: "2026-12-01".into(),
            strong_buy: 10,
            buy: 5,
            hold: 5,
            sell: 0,
            strong_sell: 0,
            updated_at: 1_796_300_000,
        },
        AnalystRecommendationRecord {
            symbol: "ACME".into(),
            period: "2026-09-01".into(),
            strong_buy: 5,
            buy: 5,
            hold: 10,
            sell: 0,
            strong_sell: 0,
            updated_at: 1_796_300_000,
        },
    ];
    let ar = compute_analyst_rating_stats(&recs);
    assert_eq!(ar.buy_pct_delta_1m_pp, None);

    let upcoming_only = vec![EarningsRecord {
        symbol: "ACME".into(),
        period: "2027-02-01".into(),
        record_type: "upcoming".into(),
        quarter: Some(1),
        year: Some(2027),
        actual_eps: None,
        estimate_eps: Some(1.5),
        surprise: None,
        surprise_pct: None,
        revenue_estimate: None,
        revenue_actual: None,
        hour: Some("amc".into()),
        updated_at: 1_796_300_000,
    }];
    let er_upcoming = compute_earnings_stats(&upcoming_only, None);
    assert_eq!(er_upcoming.beats_count, None);
    assert_eq!(er_upcoming.misses_count, None);

    let derived_surprise = vec![EarningsRecord {
        symbol: "ACME".into(),
        period: "2026-09-30".into(),
        record_type: "surprise".into(),
        quarter: Some(3),
        year: Some(2026),
        actual_eps: Some(1.25),
        estimate_eps: Some(1.10),
        surprise: None,
        surprise_pct: None,
        revenue_estimate: None,
        revenue_actual: None,
        hour: None,
        updated_at: 1_796_300_000,
    }];
    let er_derived = compute_earnings_stats(&derived_surprise, None);
    assert_eq!(er_derived.beats_count, Some(1));
    assert_eq!(er_derived.misses_count, Some(0));

    let unscored_surprise = vec![EarningsRecord {
        estimate_eps: None,
        ..derived_surprise[0].clone()
    }];
    let er_unscored = compute_earnings_stats(&unscored_surprise, None);
    assert_eq!(er_unscored.beats_count, None);
    assert_eq!(er_unscored.misses_count, None);
}

#[test]
fn earnings_upcoming_filter_honors_as_of_reference_date() {
    let base = EarningsRecord {
        symbol: "ACME".into(),
        period: "2026-08-01".into(),
        record_type: "upcoming".into(),
        quarter: Some(2),
        year: Some(2026),
        actual_eps: None,
        estimate_eps: Some(1.0),
        surprise: None,
        surprise_pct: None,
        revenue_estimate: None,
        revenue_actual: None,
        hour: None,
        updated_at: 1_796_300_000,
    };
    let later = EarningsRecord {
        period: "2026-11-01".into(),
        quarter: Some(3),
        ..base.clone()
    };
    let rows = vec![base, later];

    // As of 2026-06-30 both releases are upcoming; the nearest one wins.
    let st = compute_earnings_stats(&rows, Some("2026-06-30"));
    assert_eq!(
        st.upcoming.as_ref().map(|u| u.date.as_str()),
        Some("2026-08-01")
    );

    // As of 2026-09-01 the August release is past: only November remains.
    let st = compute_earnings_stats(&rows, Some("2026-09-01"));
    assert_eq!(
        st.upcoming.as_ref().map(|u| u.date.as_str()),
        Some("2026-11-01")
    );

    // Trimmed date strings honor the pinned reference date; blank strings fall back
    // to the wall clock rather than matching ancient historical records.
    let st = compute_earnings_stats(&rows, Some(" 2026-09-01 "));
    assert_eq!(
        st.upcoming.as_ref().map(|u| u.date.as_str()),
        Some("2026-11-01")
    );
    let old_only = [EarningsRecord {
        period: "2000-01-01".into(),
        ..rows[0].clone()
    }];
    let st = compute_earnings_stats(&old_only, Some("   "));
    assert!(
        st.upcoming.is_none(),
        "blank as_of_date must not keep ancient earnings rows"
    );

    // As of 2026-12-01 nothing is upcoming.
    let st = compute_earnings_stats(&rows, Some("2026-12-01"));
    assert!(st.upcoming.is_none());
}

#[tokio::test]
async fn gapped_history_marks_wiki_and_finra_thin_and_dossier_uses_90d_insider_window() {
    let end = NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
    // 25 Wiki days every 2 days (no contiguous 7d windows) + latest 7 contiguous days = 32 rows, 1 valid 7d window.
    let mut wiki_dates: Vec<NaiveDate> = (1..=25)
        .rev()
        .map(|k| end - Duration::days(6 + k * 2))
        .collect();
    wiki_dates.extend((0..7).rev().map(|d| end - Duration::days(d)));
    let wiki_rows: Vec<DailyMetricRow> = wiki_dates
        .into_iter()
        .map(|d| DailyMetricRow {
            symbol: "GAPS".into(),
            trade_date: d.format("%Y-%m-%d").to_string(),
            wiki_views: Some(5_000),
            finra_short_vol: None,
            finra_total_vol: None,
            finra_short_ratio: None,
            updated_at: 1,
        })
        .collect();
    let wiki = compute_wiki_stats(&wiki_rows, Some("Gaps_Inc".into()), "GAPS", "Gaps Inc");
    assert_eq!(wiki.status, MetricStatus::Thin);
    assert_eq!(wiki.percentile_90d, None);
    assert!(wiki.reason.is_some());

    // 12 FINRA rows separated by 10-day gaps + latest 10 consecutive days = 22 rows, 1 valid 10d window.
    let mut finra_dates: Vec<NaiveDate> = (1..=12)
        .rev()
        .map(|k| end - Duration::days(9 + k * 10))
        .collect();
    finra_dates.extend((0..10).rev().map(|d| end - Duration::days(d)));
    let finra_rows: Vec<DailyMetricRow> = finra_dates
        .into_iter()
        .map(|d| DailyMetricRow {
            symbol: "GAPS".into(),
            trade_date: d.format("%Y-%m-%d").to_string(),
            wiki_views: None,
            finra_short_vol: Some(40_000.0),
            finra_total_vol: Some(100_000.0),
            finra_short_ratio: Some(0.40),
            updated_at: 1,
        })
        .collect();
    let finra = compute_finra_short_stats(&finra_rows);
    assert_eq!(finra.status, MetricStatus::Thin);
    assert_eq!(finra.percentile_90d, None);
    assert!(finra.reason.is_some());

    // Dossier insider query uses a 90-day cutoff (excludes trades 92 days old).
    let (svc, db) = common::svc().await;
    let today = Utc::now().date_naive();
    db.watch_ticker(
        &TickerMetadata {
            symbol: "WINS".into(),
            name: "Wins Corp".into(),
            cik: Some("0000111111".into()),
            wiki_slug: None,
            added_at: 1,
        },
        "2026-12-01T00:00:00Z",
    )
    .await
    .unwrap();
    let make_tx = |acc: &str, days_ago: i64, usd: f64| InsiderTxRecord {
        accession_no: acc.into(),
        line_idx: 0,
        symbol: "WINS".into(),
        filing_date: (today - Duration::days(days_ago))
            .format("%Y-%m-%d")
            .to_string(),
        trade_date: (today - Duration::days(days_ago))
            .format("%Y-%m-%d")
            .to_string(),
        insider_name: "CEO".into(),
        insider_title: "Chief Executive Officer".into(),
        tx_code: "P".into(),
        shares: 1_000.0,
        price: usd / 1_000.0,
        usd_value: usd,
        is_10b5_1: false,
        is_corporate_insider: true,
        is_ten_pct_owner: false,
        ownership_type: "D".into(),
        nature_of_ownership: None,
        post_tx_shares: None,
        rpt_owner_cik: None,
        is_amendment: false,
        pre_tx_shares: None,
        is_plan_flagged: false,
        is_footnote_10b5_1: false,
        is_tax_withholding: false,
        ..Default::default()
    };
    db.replace_insider_transactions_for_symbol(
        "WINS",
        "2020-01-01",
        &[
            make_tx("acc-old", 92, 500_000.0),
            make_tx("acc-new", 10, 100_000.0),
        ],
    )
    .await
    .unwrap();
    let rows = svc.scan_watchlist("flag_count", 10).await.unwrap();
    let row = rows.iter().find(|r| r.symbol == "WINS").unwrap();
    assert_eq!(row.insider_discretionary_buys_usd_90d, Some(100_000.0));
}

#[test]
fn financial_sector_label_excludes_ev_ebitda_and_says_so_in_reason() {
    let val_cache = CompanyValuationRecord {
        symbol: "BNK".into(),
        source: "finnhub".into(),
        currency: Some("USD".into()),
        finnhub_industry: Some("Regional Banks".into()),
        market_cap_usd: Some(5_000_000_000.0),
        shares_outstanding: Some(100_000_000.0),
        pe_ttm: Some(10.0),
        forward_pe: None,
        pb_annual: Some(1.0),
        equity_p_fcf_ttm: None,
        ev_to_ebitda_ttm: Some(19.0),
        operating_margin_ttm_pct: None,
        week_52_high: None,
        week_52_low: None,
        series_json: Some(r#"{"ev_ebitda":[12.0,14.0,16.0,18.0]}"#.into()),
        updated_at: 1_796_300_000,
    };
    let stats = compute_valuation_stats(None, Some(&val_cache), &[]);
    assert!(
        stats.ev_ebitda.is_none(),
        "financial-sector EV/EBITDA must be excluded"
    );
    assert!(
        stats
            .reason
            .as_deref()
            .is_some_and(|r| r.contains("financial/REIT sector excluded")),
        "the exclusion must be disclosed in the reason: {:?}",
        stats.reason
    );
}

#[test]
fn fintech_industry_label_does_not_suppress_valuation_multiples() {
    // A "Financial Technology" label is not a bank/insurer: SIC-classified
    // GeneralCorporate issuers must keep EV/EBITDA and FCF yield.
    let val_cache = CompanyValuationRecord {
        symbol: "FINT".into(),
        source: "finnhub".into(),
        currency: Some("USD".into()),
        finnhub_industry: Some("Financial Technology".into()),
        market_cap_usd: Some(5_000_000_000.0),
        shares_outstanding: Some(100_000_000.0),
        pe_ttm: Some(10.0),
        forward_pe: None,
        pb_annual: Some(1.0),
        equity_p_fcf_ttm: Some(20.0),
        ev_to_ebitda_ttm: Some(19.0),
        operating_margin_ttm_pct: None,
        week_52_high: None,
        week_52_low: None,
        series_json: None,
        updated_at: 1_796_300_000,
    };
    let stats = compute_valuation_stats(None, Some(&val_cache), &[]);
    assert_eq!(stats.ev_ebitda, Some(19.0));
    assert_eq!(stats.fcf_yield_pct, Some(5.0));
    assert!(
        !stats
            .suppressed_multiples
            .iter()
            .any(|s| s.reason.contains("financial/REIT sector excluded")),
        "fintech must not be sector-suppressed: {:?}",
        stats.suppressed_multiples
    );
}

#[test]
fn empirical_flags_doc_parity_is_exact() {
    use std::collections::BTreeSet;
    let flags_src =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/stats/flags.rs"))
            .expect("flags.rs");
    let eval_start = flags_src
        .find("pub fn evaluate_empirical_flags(")
        .expect("evaluate_empirical_flags start");
    let eval_end = flags_src
        .find("pub fn describe_flag(")
        .expect("describe_flag start");
    let eval_src = &flags_src[eval_start..eval_end];
    assert!(
        !eval_src.contains("flags.push(\""),
        "evaluate_empirical_flags must push via typed EmpiricalFlag variants, not raw strings"
    );

    let mut emitted: BTreeSet<String> = BTreeSet::new();
    for flag in crowd_vs_cash::stats::EmpiricalFlag::ALL {
        let variant_ref = format!("EmpiricalFlag::{flag:?}");
        assert!(
            eval_src.contains(&variant_ref),
            "variant `{variant_ref}` is not emitted in evaluate_empirical_flags"
        );
        emitted.insert(flag.as_str().to_string());
    }
    assert_eq!(
        emitted.len(),
        47,
        "EmpiricalFlag count changed ({}); update describe_flag and this expectation",
        emitted.len()
    );

    for code in &emitted {
        let desc = crowd_vs_cash::stats::describe_flag(code);
        assert_eq!(
            desc.code, code,
            "flag `{code}` missing explicit describe_flag arm"
        );
        assert_ne!(
            desc.label, "Empirical flag",
            "flag `{code}` fell through to generic describe_flag fallback"
        );
        assert!(
            !desc.plain_english.trim().is_empty(),
            "flag `{code}` has empty plain_english description"
        );
    }
}

#[test]
fn enterprise_value_includes_preferred_stock_and_minority_interest() {
    let val_cache = CompanyValuationRecord {
        symbol: "EVT".into(),
        source: "finnhub".into(),
        currency: Some("USD".into()),
        finnhub_industry: Some("Industrial Conglomerates".into()),
        market_cap_usd: Some(100_000_000.0),
        shares_outstanding: None,
        pe_ttm: None,
        forward_pe: None,
        pb_annual: None,
        equity_p_fcf_ttm: None,
        ev_to_ebitda_ttm: None,
        operating_margin_ttm_pct: None,
        week_52_high: None,
        week_52_low: None,
        series_json: None,
        updated_at: 1_796_300_000,
    };
    let mut row = xbrl_row("2026-03-31", "Q1");
    row.total_debt_usd = Some(0.0);
    row.cash_st_inv_usd = Some(0.0);
    row.preferred_stock_usd = Some(10_000_000.0);
    row.minority_interest_usd = Some(50_000_000.0);
    let stats = compute_valuation_stats(None, Some(&val_cache), &[row]);
    // Hand-computed: 100M market cap + 0 debt + 10M preferred + 50M minority
    // interest - 0 cash = 160M (the pre-fix formula returned 100M).
    assert_eq!(stats.enterprise_value_usd, Some(160_000_000.0));
}

#[test]
fn equity_p_fcf_ttm_backs_the_fcf_yield_fallback() {
    let val_cache = CompanyValuationRecord {
        symbol: "PFCF".into(),
        source: "finnhub".into(),
        currency: Some("USD".into()),
        finnhub_industry: Some("Technology".into()),
        market_cap_usd: Some(1_000_000_000.0),
        shares_outstanding: Some(100_000_000.0),
        pe_ttm: None,
        forward_pe: None,
        pb_annual: None,
        equity_p_fcf_ttm: Some(25.0),
        ev_to_ebitda_ttm: None,
        operating_margin_ttm_pct: None,
        week_52_high: None,
        week_52_low: None,
        series_json: None,
        updated_at: 1_796_300_000,
    };
    let stats = compute_valuation_stats(None, Some(&val_cache), &[]);
    // The stored multiple is price / FCF: yield = 100 / 25 = 4%.
    assert_eq!(stats.fcf_yield_pct, Some(4.0));
}

#[test]
fn percentiles_probabilities_and_poisson_tails_stay_in_range() {
    // Boundary/corrupt inputs: every bounded output keeps its bounds.
    let series = [
        vec![1.0, 2.0, 3.0, 4.0, 5.0],
        vec![f64::NAN, f64::INFINITY, 1.0, 2.0],
        vec![-1e300, 1e300],
    ];
    for s in &series {
        if let Some(p) = empirical_percentile(s, 5.0) {
            assert!((0.0..=100.0).contains(&p), "percentile out of range: {p}");
        }
    }
    assert!(empirical_percentile(&[], 5.0).is_none());
    // Poisson upper tails are probabilities, never outside [0, 1].
    for (k, lam) in [(0_usize, 0.15), (50, 3.0), (500, 250.0), (800, 750.0)] {
        let p = poisson_upper_tail(k, lam);
        assert!((0.0..=1.0).contains(&p), "poisson tail out of range: {p}");
    }
    // log_mad_z never leaks NaN for extreme but valid counts.
    let z = crowd_vs_cash::stats::log_mad_z(&[1.0, 2.0, 3.0], 1e12);
    assert!(z.is_none_or(f64::is_finite));
}

#[test]
fn earnings_surprise_uses_absolute_estimate_and_nulls_penny_estimates() {
    let mk = |period: &str, actual: Option<f64>, est: Option<f64>| EarningsRecord {
        symbol: "NEG".into(),
        period: period.into(),
        record_type: "surprise".into(),
        quarter: Some(1),
        year: Some(2025),
        actual_eps: actual,
        estimate_eps: est,
        surprise: None,
        surprise_pct: None,
        revenue_estimate: None,
        revenue_actual: None,
        hour: None,
        updated_at: 1_796_300_000,
    };
    let rows = vec![
        // Beat on a negative estimate stays positive: (0.10 - (-0.50)) / |−0.50| = +120%.
        mk("2025-06-30", Some(0.10), Some(-0.50)),
        // Penny estimate (|est| < $0.01): the percentage surprise is undefined;
        // the signed surprise still counts as a miss.
        mk("2025-03-31", Some(-0.05), Some(0.005)),
    ];
    let stats = compute_earnings_stats(&rows, None);
    assert_eq!(stats.beats_count, Some(1));
    assert_eq!(stats.misses_count, Some(1));
}

#[test]
fn finra_zero_volume_days_are_excluded_without_stored_ratio_fallback() {
    // Zero total volume rows have undefined short% (0/0) and must be excluded
    // rather than carrying forward a stale stored short_pct.
    let mut rows = synthetic_daily_rows(60);
    for r in &mut rows {
        r.finra_short_vol = Some(0.0);
        r.finra_total_vol = Some(0.0);
    }
    let stats = compute_finra_short_stats(&rows);
    assert_eq!(stats.status, MetricStatus::Thin);
    assert_eq!(stats.latest_short_pct, None);
    assert_eq!(stats.median_90d_short_pct, None);
}

#[test]
fn valuation_mcap_fallback_eps_neg_zero_word_boundaries_and_insider_meta() {
    // 1. Implied XBRL mcap fallback flags single-class / 1:1 ADS assumption.
    let quote = MarketQuoteRecord {
        symbol: "ADR".into(),
        source: "finnhub".into(),
        price: 100.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(1_796_300_000),
        updated_at: 1_796_300_000,
    };
    let mut row = xbrl_row("2025-12-31", "FY");
    row.net_income_usd = Some(100_000_000.0);
    row.diluted_shares = Some(10_000_000.0);
    let val = compute_valuation_stats(Some(&quote), None, &[row]);
    assert_eq!(
        val.confidence_flag.as_deref(),
        Some("xbrl_implied_mcap_fallback")
    );
    assert!(
        val.reason
            .as_deref()
            .unwrap_or("")
            .contains("quote*XBRL_diluted_shares")
    );

    // 2. EPS revision treats -0.0 identically to +0.0 (both trigger current * prior <= 0.0 guard).
    let base = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
    for curr_eps in [-0.0, 0.0] {
        let zero_rev = compute_eps_revision_stats(
            &[
                EpsEstimateSnapshotRecord {
                    symbol: "Z".into(),
                    target_period: "2027Q1".into(),
                    captured_date: base.format("%Y-%m-%d").to_string(),
                    eps_estimate: 0.50,
                    revenue_est: None,
                },
                EpsEstimateSnapshotRecord {
                    symbol: "Z".into(),
                    target_period: "2027Q1".into(),
                    captured_date: (base + Duration::days(30)).format("%Y-%m-%d").to_string(),
                    eps_estimate: curr_eps,
                    revenue_est: None,
                },
            ],
            Some("2027Q1"),
        );
        assert_eq!(zero_rev.rev_30d_pct, None);
        assert_eq!(
            zero_rev.confidence_flag.as_deref(),
            Some("near_zero_eps_denominator")
        );
    }

    // 3. Headline classifier enforces word boundaries (no "eps" in "PepsiCo" or "cto"/"dies" in "sector studies").
    assert_eq!(
        classify_headline_event_type("PepsiCo launches new beverage line", "2026-12-04", &[]),
        "unclassified_narrative"
    );
    assert_eq!(
        classify_headline_event_type(
            "Tech sector studies cool new chip design",
            "2026-12-04",
            &[]
        ),
        "unclassified_narrative"
    );

    // 4. Insider stake_change_pct rejects pre < 0 while keeping true pre == 0, and fetch-cap preserves post_ipo_window.
    let bad_buy = InsiderTxRecord {
        accession_no: "acc-bad".into(),
        line_idx: 0,
        symbol: "IPO".into(),
        filing_date: "2026-11-20".into(),
        trade_date: "2026-11-20".into(),
        insider_name: "ALICE".into(),
        insider_title: "CEO".into(),
        tx_code: "P".into(),
        shares: 1_000.0,
        price: 10.0,
        usd_value: 10_000.0,
        is_10b5_1: false,
        is_corporate_insider: true,
        is_ten_pct_owner: false,
        ownership_type: "D".into(),
        nature_of_ownership: None,
        post_tx_shares: Some(500.0), // pre = -500 -> invalid
        rpt_owner_cik: None,
        is_amendment: false,
        pre_tx_shares: None,
        is_plan_flagged: false,
        is_footnote_10b5_1: false,
        is_tax_withholding: false,
        ..Default::default()
    };
    let sell = InsiderTxRecord {
        accession_no: "acc-sell".into(),
        tx_code: "S".into(),
        post_tx_shares: Some(5_000.0),
        ..bad_buy.clone()
    };
    let mut ins = compute_insider_stats(&[bad_buy, sell], true, 5);
    let notable = ins.notable_rows.as_ref().unwrap();
    let buy_row = notable
        .rows
        .iter()
        .find(|r| notable.cell(r, "side").and_then(|v| v.as_str()) == Some("P"))
        .unwrap();
    assert!(notable.cell(buy_row, "stake_chg_pct").unwrap().is_null());

    assert_eq!(ins.status, MetricStatus::Suspect);
    assert_eq!(ins.confidence_flag.as_deref(), Some("post_ipo_window"));
    apply_insider_sync_meta(
        &mut ins,
        Some(&InsiderSyncMetaRecord {
            symbol: "IPO".into(),
            skipped_non_issuer_filings: 2,
            truncated_by_fetch_cap: true,
            updated_at: 1,
        }),
    );
    assert_eq!(ins.confidence_flag.as_deref(), Some("post_ipo_window"));
    assert_eq!(ins.truncated_by_fetch_cap, Some(true));
    assert!(ins.reason.as_deref().unwrap_or("").contains("fetch cap"));
}

#[test]
fn net_liquidity_hy_ig_and_sofr_iorb_derived_series_and_percentiles() {
    use crowd_vs_cash::db::repo::MacroSeriesObservationRecord;
    use crowd_vs_cash::service::summarize_fred_series;
    use crowd_vs_cash::stats::{
        DERIVED_HY_IG_SPREAD_SPEC, DERIVED_NET_LIQUIDITY_SPEC, DERIVED_SOFR_IORB_SPEC,
        compute_hy_ig_spread_series, compute_net_liquidity_series, compute_sofr_iorb_spread_series,
    };

    let start = NaiveDate::from_ymd_opt(2025, 12, 3).unwrap();
    let mut walcl = Vec::new();
    let mut tga = Vec::new();
    let mut rrp = Vec::new();
    for w in 0..30 {
        let d = (start + Duration::weeks(w)).format("%Y-%m-%d").to_string();
        walcl.push(MacroSeriesObservationRecord {
            series_id: "WALCL".into(),
            observation_date: d.clone(),
            value: 7000.0 + w as f64 * 10.0,
            fetched_at: 1,
        });
        tga.push(MacroSeriesObservationRecord {
            series_id: "WTREGEN".into(),
            observation_date: d.clone(),
            value: 800.0 - w as f64 * 2.0,
            fetched_at: 1,
        });
        rrp.push(MacroSeriesObservationRecord {
            series_id: "RRPONTSYD".into(),
            observation_date: d,
            value: 200.0,
            fetched_at: 1,
        });
    }

    let net_liq = compute_net_liquidity_series(&walcl, &tga, &rrp);
    assert_eq!(net_liq.len(), 30);
    // w=29: 7290 - 742 - 200 = 6348
    assert!((net_liq.last().unwrap().value - 6348.0).abs() < 1e-6);

    let summary = summarize_fred_series(&DERIVED_NET_LIQUIDITY_SPEC, &net_liq).unwrap();
    assert!((summary.latest_value - 6348.0).abs() < 1e-6);
    // +12 USD bn per week => 4w = +48, 13w = +156
    assert!((summary.change_4w.unwrap() - 48.0).abs() < 1e-6);
    assert!((summary.change_13w.unwrap() - 156.0).abs() < 1e-6);
    assert!(summary.percentile_52w.unwrap() >= 95.0);

    let hy = vec![MacroSeriesObservationRecord {
        series_id: "BAMLH0A0HYM2".into(),
        observation_date: "2026-12-04".into(),
        value: 3.45,
        fetched_at: 1,
    }];
    let ig = vec![MacroSeriesObservationRecord {
        series_id: "BAMLC0A0CM".into(),
        observation_date: "2026-12-04".into(),
        value: 0.95,
        fetched_at: 1,
    }];
    let hy_ig = compute_hy_ig_spread_series(&hy, &ig);
    assert_eq!(hy_ig.len(), 1);
    assert!((hy_ig[0].value - 2.50).abs() < 1e-6);
    let hy_ig_sum = summarize_fred_series(&DERIVED_HY_IG_SPREAD_SPEC, &hy_ig).unwrap();
    assert_eq!(hy_ig_sum.unit, "%");

    let sofr = vec![MacroSeriesObservationRecord {
        series_id: "SOFR".into(),
        observation_date: "2026-12-04".into(),
        value: 4.48,
        fetched_at: 1,
    }];
    let iorb = vec![MacroSeriesObservationRecord {
        series_id: "IORB".into(),
        observation_date: "2026-12-04".into(),
        value: 4.40,
        fetched_at: 1,
    }];
    let sofr_iorb = compute_sofr_iorb_spread_series(&sofr, &iorb);
    assert_eq!(sofr_iorb.len(), 1);
    assert!((sofr_iorb[0].value - 8.0).abs() < 1e-6);
    let sofr_sum = summarize_fred_series(&DERIVED_SOFR_IORB_SPEC, &sofr_iorb).unwrap();
    assert_eq!(sofr_sum.unit, "bps");
}

#[test]
fn implied_fed_path_normalizes_cut_hold_hike_and_merges_cross_venue_spreads() {
    use crowd_vs_cash::sources::polymarket::{MarketSignals, PredictionMarketCandidate};
    use crowd_vs_cash::stats::{compute_implied_fed_path, merge_cross_venue_macro_markets};

    let mk = |venue: &str, id: &str, title: &str, prob: f64, vol: f64, cat: &str| {
        PredictionMarketCandidate {
            venue: venue.into(),
            external_id: id.into(),
            title: title.into(),
            yes_prob: Some(prob),
            volume_usd: Some(vol),
            end_date: Some("2026-06-17T18:00:00Z".into()),
            url: Some(format!("https://{venue}.example/{id}")),
            matched_query: Some(cat.into()),
            signals: MarketSignals::default(),
            sibling_count: 0,
        }
    };

    let rate_contracts = vec![
        mk(
            "polymarket",
            "c25",
            "Fed cuts rates by 25 bps in June 2026?",
            0.55,
            400_000.0,
            "Rates",
        ),
        mk(
            "polymarket",
            "c50",
            "Fed cuts rates by 50 bps in June 2026?",
            0.15,
            200_000.0,
            "Rates",
        ),
        mk(
            "polymarket",
            "hold",
            "Fed no change in interest rates in June 2026?",
            0.25,
            350_000.0,
            "Rates",
        ),
        mk(
            "polymarket",
            "hike",
            "Fed rate hike in June 2026?",
            0.05,
            100_000.0,
            "Rates",
        ),
    ];
    let path = compute_implied_fed_path(&rate_contracts);
    assert_eq!(path.len(), 1);
    assert_eq!(path[0].meeting, "Jun 2026");
    assert!((path[0].cut_prob_pct - 70.0).abs() < 1e-6);
    assert!((path[0].hold_prob_pct - 25.0).abs() < 1e-6);
    assert!((path[0].hike_prob_pct - 5.0).abs() < 1e-6);
    assert!(
        ((path[0].cut_prob_pct + path[0].hold_prob_pct + path[0].hike_prob_pct) - 100.0).abs()
            < 1e-6
    );

    let poly = vec![mk(
        "polymarket",
        "rec-poly",
        "US Recession in 2026?",
        0.34,
        1_000_000.0,
        "Recession",
    )];
    let kalshi = vec![mk(
        "kalshi",
        "KXRECESSION-26",
        "Will the US enter a recession in 2026?",
        0.28,
        500_000.0,
        "Recession",
    )];
    let merged = merge_cross_venue_macro_markets(&poly, &kalshi);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].spread_pp, Some(6.0));
    assert!((merged[0].consensus_prob_pct - 31.0).abs() < 1e-6);
    assert_eq!(merged[0].polymarket_volume_usd, Some(1_000_000.0));
    assert_eq!(merged[0].kalshi_notional_volume_usd, Some(500_000.0));
    assert_eq!(merged[0].total_volume_usd, None);
    assert_eq!(merged[0].venues, vec!["polymarket", "kalshi"]);
}

#[test]
fn cross_venue_merge_never_fuses_distinct_fomc_meetings() {
    use crowd_vs_cash::sources::polymarket::{MarketSignals, PredictionMarketCandidate};
    use crowd_vs_cash::stats::merge_cross_venue_macro_markets;
    let mk = |venue: &str, id: &str, title: &str, prob: f64, vol: f64| PredictionMarketCandidate {
        venue: venue.into(),
        external_id: id.into(),
        title: title.into(),
        yes_prob: Some(prob),
        volume_usd: Some(vol),
        end_date: Some("2026-09-16T18:00:00Z".into()),
        url: Some(format!("https://{venue}.example/{id}")),
        matched_query: Some("Rates".into()),
        signals: MarketSignals::default(),
        sibling_count: 0,
    };
    // Same action, different meetings: a June cut and a September cut are
    // different questions and must never fuse into one "consensus" row.
    let poly = vec![mk(
        "polymarket",
        "fed-june",
        "Will the Fed cut rates in June 2026?",
        0.40,
        1_000_000.0,
    )];
    let kalshi = vec![mk(
        "kalshi",
        "KXFEDDECISION-26SEP-C25",
        "Will the Fed cut rates in September 2026?",
        0.20,
        500_000.0,
    )];
    let merged = merge_cross_venue_macro_markets(&poly, &kalshi);
    assert_eq!(
        merged.len(),
        2,
        "distinct FOMC meetings must stay separate rows: {merged:?}"
    );
    assert!(
        merged.iter().all(|m| m.spread_pp.is_none()),
        "no cross-venue spread may be reported between different meetings"
    );

    // Same month, different qualifier: "by June" is cumulative through June
    // and must not fuse with the June-meeting contract.
    let poly_by = vec![mk(
        "polymarket",
        "fed-by-june",
        "Will the Fed cut rates by June 2026?",
        0.55,
        800_000.0,
    )];
    let kalshi_in = vec![mk(
        "kalshi",
        "KXFEDDECISION-26JUN-C25",
        "Will the Fed cut rates in June 2026?",
        0.35,
        400_000.0,
    )];
    let merged_q = merge_cross_venue_macro_markets(&poly_by, &kalshi_in);
    assert_eq!(
        merged_q.len(),
        2,
        "in-June vs by-June are different questions: {merged_q:?}"
    );
}

#[test]
fn macro_news_velocity_detects_narrative_surges_with_baseline_guard() {
    use crowd_vs_cash::stats::compute_macro_news_velocity;

    let now_ts = 1_796_600_000_i64;
    let mut rows = Vec::new();
    // 25 days of quiet baseline (1 inflation headline 20d ago)
    rows.push(TextEvidenceRecord {
        id: "base1".into(),
        symbol: "__MACRO__".into(),
        source: "google_news".into(),
        published_at: now_ts - 22 * 86_400,
        title_or_text: "Inflation cools modestly in core PCE reading - Reuters".into(),
        url: None,
    });
    // Recent 3d surge: 4 distinct Rate Hike stories + 1 duplicate
    for (i, title) in [
        "Fed officials warn a rate hike remains on the table - Reuters",
        "Markets price in hawkish tightening risk after hot CPI - Bloomberg",
        "Treasury yields jump as traders debate another rate hike - CNBC",
        "Fed officials warn a rate hike remains on the table - Local Daily",
        "Higher for longer policy could force Fed to raise rates - WSJ",
    ]
    .iter()
    .enumerate()
    {
        rows.push(TextEvidenceRecord {
            id: format!("rec{i}"),
            symbol: "__MACRO__".into(),
            source: "google_news".into(),
            published_at: now_ts - (i as i64) * 3_600,
            title_or_text: (*title).into(),
            url: None,
        });
    }

    let vel = compute_macro_news_velocity(&rows, now_ts);
    assert_eq!(vel.status, MetricStatus::Ok);
    assert_eq!(vel.total_clusters_3d, 4);
    let hike_surge = vel
        .theme_surges
        .iter()
        .find(|s| s.theme == "Rate Hike")
        .expect("Rate Hike surge should fire");
    assert_eq!(hike_surge.clusters_3d, 4);
    assert_eq!(hike_surge.avg_3d_over_30d, 0.0);
    assert!(hike_surge.ratio_to_30d_avg.is_none());

    // Positive-baseline surge also computes exact ratio >= 3.0.
    rows.push(TextEvidenceRecord {
        id: "base2".into(),
        symbol: "__MACRO__".into(),
        source: "reuters".into(),
        published_at: now_ts - 18 * 86_400,
        title_or_text: "Fed officials discuss potential rate hike timing - Reuters".into(),
        url: None,
    });
    let vel_pos = compute_macro_news_velocity(&rows, now_ts);
    let pos_surge = vel_pos
        .theme_surges
        .iter()
        .find(|s| s.theme == "Rate Hike")
        .expect("Rate Hike surge with positive baseline should fire");
    assert!(pos_surge.ratio_to_30d_avg.unwrap() >= 3.0);
}

#[test]
fn yield_curve_copper_gold_and_macro_synthesis_divergence_flags() {
    use crowd_vs_cash::service::{EvidenceItem, FredSeriesSummary};
    use crowd_vs_cash::stats::{
        CftcCotStats, CrossVenueMacroMarket, compute_copper_gold_metric,
        compute_yield_curve_states, evaluate_macro_regime_synthesis,
    };

    let fred = vec![
        FredSeriesSummary {
            series_id: "T10Y2Y".into(),
            label: "10Y-2Y Treasury Spread".into(),
            category: "Rates & Credit".into(),
            unit: "%".into(),
            observation_date: "2026-12-04".into(),
            latest_value: 0.35,
            change_4w: Some(0.18),
            change_13w: None,
            percentile_52w: Some(92.0),
            level_band: None,
            ..Default::default()
        },
        FredSeriesSummary {
            series_id: "DFII10".into(),
            label: "10Y TIPS Real Yield".into(),
            category: "Rates & Credit".into(),
            unit: "%".into(),
            observation_date: "2026-12-04".into(),
            latest_value: 1.95,
            change_4w: Some(-0.15),
            change_13w: None,
            percentile_52w: Some(40.0),
            level_band: None,
            ..Default::default()
        },
        FredSeriesSummary {
            series_id: "ICSA".into(),
            label: "Initial Jobless Claims".into(),
            category: "Labor".into(),
            unit: "persons".into(),
            observation_date: "2026-12-04".into(),
            latest_value: 210_000.0,
            change_4w: Some(-10_000.0),
            change_13w: None,
            percentile_52w: Some(15.0),
            level_band: None,
            ..Default::default()
        },
        FredSeriesSummary {
            series_id: "SAHMREALTIME".into(),
            label: "Sahm Rule Recession Indicator".into(),
            category: "Recession".into(),
            unit: "pp".into(),
            observation_date: "2026-12-04".into(),
            latest_value: 0.20,
            change_4w: Some(0.0),
            change_13w: None,
            percentile_52w: Some(25.0),
            level_band: None,
            ..Default::default()
        },
        FredSeriesSummary {
            series_id: "VIXCLS".into(),
            label: "Spot VIX".into(),
            category: "Volatility".into(),
            unit: "index".into(),
            observation_date: "2026-12-04".into(),
            latest_value: 26.5,
            change_4w: Some(6.0),
            change_13w: None,
            percentile_52w: Some(88.0),
            level_band: None,
            ..Default::default()
        },
    ];

    let curves = compute_yield_curve_states(&fred);
    assert_eq!(curves.len(), 1);
    assert_eq!(curves[0].regime, "bull_steepening");

    let mk_cot = |code: &str, name: &str, pct_oi: f64, pctl: f64| CftcCotStats {
        status: MetricStatus::Ok,
        reason: None,
        as_of: Some("2026-12-01".into()),
        contract_code: code.into(),
        market_name: name.into(),
        open_interest_contracts: Some(500_000.0),
        noncomm_long_contracts: Some(200_000.0),
        noncomm_short_contracts: Some(100_000.0),
        noncomm_net_contracts: Some(100_000.0),
        noncomm_net_pct_oi: Some(pct_oi),
        noncomm_net_4w_change_contracts: Some(15_000.0),
        percentile_52w: Some(pctl),
        sample_weeks: 52,
        report_type: None,
        fast_money_label: None,
        slow_money_label: None,
        fast_money_net_contracts: None,
        fast_money_net_pct_oi: None,
        fast_money_percentile_52w: None,
        slow_money_net_contracts: None,
        slow_money_net_pct_oi: None,
        slow_money_percentile_52w: None,
        fast_vs_slow_divergence_pp: None,
        percentile_band: None,
        fast_slow_divergence_elevated: false,
    };

    let cot = vec![
        mk_cot("13874A", "E-MINI S&P 500", 14.0, 94.0),
        mk_cot("085692", "COPPER", -12.0, 6.0),
        mk_cot("088691", "GOLD", 24.0, 82.0),
        mk_cot("1170E1", "VIX FUTURES", -18.0, 12.0),
    ];

    let cg = compute_copper_gold_metric(&cot, None, None).unwrap();
    assert_eq!(cg.stance, crowd_vs_cash::stats::CopperGoldStance::FearFavored);
    assert_eq!(cg.positioning_spread_pp, Some(-36.0));

    let cot_rounding = vec![
        mk_cot("085692", "COPPER", 2.36, 50.0),
        mk_cot("088691", "GOLD", 28.34, 50.0),
    ];
    let cg_rounding = compute_copper_gold_metric(&cot_rounding, None, None).unwrap();
    assert_eq!(cg_rounding.positioning_spread_pp, Some(-25.98));
    assert!(
        cg_rounding
            .summary
            .contains("Copper +2.36% OI vs. Gold +28.34% OI (spread -25.98 pp;"),
        "displayed operands and unrounded spread agree at 2dp: {}",
        cg_rounding.summary
    );

    let markets = vec![CrossVenueMacroMarket {
        category: "Recession".into(),
        title: "US Recession in 2026?".into(),
        consensus_prob_pct: 36.0,
        spread_pp: Some(4.0),
        polymarket_prob_pct: Some(38.0),
        kalshi_prob_pct: Some(34.0),
        polymarket_volume_usd: Some(300_000.0),
        kalshi_notional_volume_usd: Some(200_000.0),
        total_volume_usd: None,
        end_date: None,
        venues: vec!["polymarket".into(), "kalshi".into()],
        urls: vec![],
        is_wide_spread: false,
    }];
    let headlines = vec![
        EvidenceItem {
            date: "2026-12-05".into(),
            source: "google_news".into(),
            text: "Economists warn recession risk rises on hawkish Fed".into(),
        },
        EvidenceItem {
            date: "2026-12-05".into(),
            source: "google_news".into(),
            text: "Stagflation fears grow as growth slows".into(),
        },
    ];

    let synth = evaluate_macro_regime_synthesis(
        &fred,
        &cot,
        &markets,
        None,
        &headlines,
        &curves,
        Some(&cg),
    );
    assert!(synth.extreme_flags.iter().any(|f| f.contains("10Y-2Y")));
    assert!(synth.extreme_flags.iter().any(|f| f.contains("COPPER")));
    assert!(
        synth
            .divergence_flags
            .iter()
            .any(|f| f.contains("Narrative vs. labor"))
    );
    assert!(
        synth
            .divergence_flags
            .iter()
            .any(|f| f.contains("Equities vs. commodities"))
    );
    assert!(
        synth
            .divergence_flags
            .iter()
            .any(|f| f.contains("Volatility divergence"))
    );
    assert!((3..=5).contains(&synth.banner_lines.len()));
}

#[test]
fn macro_historical_diff_and_upcoming_catalyst_calendar() {
    use std::collections::BTreeMap;

    use crowd_vs_cash::db::repo::MacroSeriesObservationRecord;
    use crowd_vs_cash::sources::fred;
    use crowd_vs_cash::stats::{
        MacroDiffWindow, build_upcoming_macro_catalysts, compute_macro_historical_diff,
    };

    let spec = *fred::MACRO_FRED_SERIES
        .iter()
        .find(|s| s.id == "T10Y2Y")
        .unwrap();
    let obs = vec![
        MacroSeriesObservationRecord {
            series_id: "T10Y2Y".into(),
            observation_date: "2026-11-27".into(),
            value: 0.20,
            fetched_at: 1,
        },
        MacroSeriesObservationRecord {
            series_id: "T10Y2Y".into(),
            observation_date: "2026-12-04".into(),
            value: 0.35,
            fetched_at: 1,
        },
    ];
    let today = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
    let diff = compute_macro_historical_diff(MacroDiffWindow::Days7, today, &[(spec, obs)], &[]);
    assert_eq!(diff.window, "7d");
    assert_eq!(diff.fred_changes.len(), 1);
    assert!((diff.fred_changes[0].delta - 0.15).abs() < 1e-6);

    let mut overrides = BTreeMap::new();
    overrides.insert(
        "CPI".to_string(),
        NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(),
    );
    // Even if a daily FRED FOMC release date (Sunday) is present in overrides, FOMC must
    // use the official Federal Reserve Day-2 decision date (2026-12-09).
    overrides.insert("FOMC".to_string(), today);
    let catalysts = build_upcoming_macro_catalysts(today, &overrides);
    assert_eq!(catalysts.len(), 4);
    let cpi = catalysts.iter().find(|c| c.event == "CPI").unwrap();
    assert_eq!(cpi.date, "2026-12-10");
    assert_eq!(cpi.source, "fred");
    let fomc = catalysts.iter().find(|c| c.event == "FOMC").unwrap();
    assert_eq!(fomc.date, "2026-12-09");
    assert_eq!(fomc.days_away, 3);
    assert_eq!(fomc.source, "fomc_schedule");
    // NFP for Jan 2027 must shift from New Year's Day (2027-01-01) to second Friday (2027-01-08).
    let nfp = catalysts.iter().find(|c| c.event == "NFP").unwrap();
    assert_eq!(nfp.date, "2027-01-08");
    assert_eq!(nfp.days_away, 33);
    assert_eq!(nfp.source, "estimated_schedule");
}

#[test]
fn macro_catalyst_fomc_schedule_and_nfp_holiday_shifts() {
    use std::collections::BTreeMap;

    use crowd_vs_cash::stats::{build_upcoming_macro_catalysts, is_us_federal_holiday};

    let empty = BTreeMap::new();

    // US federal holiday checks (actual + observed Friday/Monday rules).
    assert!(is_us_federal_holiday(
        NaiveDate::from_ymd_opt(2027, 1, 1).unwrap()
    )); // New Year's Day (Fri)
    assert!(is_us_federal_holiday(
        NaiveDate::from_ymd_opt(2026, 7, 3).unwrap()
    )); // Jul 4 Sat -> observed Fri Jul 3
    assert!(is_us_federal_holiday(
        NaiveDate::from_ymd_opt(2025, 7, 4).unwrap()
    )); // Independence Day (Fri)
    assert!(is_us_federal_holiday(
        NaiveDate::from_ymd_opt(2027, 12, 31).unwrap()
    )); // Jan 1 2028 Sat -> observed Fri Dec 31 2027
    assert!(!is_us_federal_holiday(
        NaiveDate::from_ymd_opt(2027, 1, 8).unwrap()
    ));

    // Mid-week after New Year's Day 2027 must still return Jan 8 (not skip to Feb).
    let jan_4_2027 = NaiveDate::from_ymd_opt(2027, 1, 4).unwrap();
    let jan_catalysts = build_upcoming_macro_catalysts(jan_4_2027, &empty);
    let nfp_jan = jan_catalysts.iter().find(|c| c.event == "NFP").unwrap();
    assert_eq!(nfp_jan.date, "2027-01-08");

    // July 2025 (Jul 4 is Friday) and July 2026 (Jul 3 is observed Friday) shift to 2nd Friday.
    let jul_2025 =
        build_upcoming_macro_catalysts(NaiveDate::from_ymd_opt(2025, 6, 15).unwrap(), &empty);
    assert_eq!(
        jul_2025.iter().find(|c| c.event == "NFP").unwrap().date,
        "2025-07-11"
    );
    let jul_2026 =
        build_upcoming_macro_catalysts(NaiveDate::from_ymd_opt(2026, 6, 15).unwrap(), &empty);
    assert_eq!(
        jul_2026.iter().find(|c| c.event == "NFP").unwrap().date,
        "2026-07-10"
    );

    // Official revised 2027 FOMC calendar (June 8-9 -> Jun 9; Nov 16-17 -> Nov 17) + 2028+ fallback.
    let may_2027 =
        build_upcoming_macro_catalysts(NaiveDate::from_ymd_opt(2027, 5, 1).unwrap(), &empty);
    let fomc_jun = may_2027.iter().find(|c| c.event == "FOMC").unwrap();
    assert_eq!(fomc_jun.date, "2027-06-09");
    assert_eq!(fomc_jun.source, "fomc_schedule");

    let oct_2027 =
        build_upcoming_macro_catalysts(NaiveDate::from_ymd_opt(2027, 10, 1).unwrap(), &empty);
    let fomc_nov = oct_2027.iter().find(|c| c.event == "FOMC").unwrap();
    assert_eq!(fomc_nov.date, "2027-11-17");
    assert_eq!(fomc_nov.source, "fomc_schedule");

    let feb_2028 =
        build_upcoming_macro_catalysts(NaiveDate::from_ymd_opt(2028, 2, 1).unwrap(), &empty);
    let fomc_extrap = feb_2028.iter().find(|c| c.event == "FOMC").unwrap();
    assert_eq!(fomc_extrap.date, "2028-03-08");
    assert_eq!(fomc_extrap.source, "estimated_schedule");
}

#[test]
fn news_velocity_nulls_ratio_on_cold_start_and_truncated_provider_baselines() {
    let now_ts = Utc
        .with_ymd_and_hms(2026, 12, 6, 16, 0, 0)
        .unwrap()
        .timestamp();

    // 1. Cold-start (1-day span) with high volume must NOT emit 143.00x against a 1.0 floor.
    let mut cold_rows = Vec::new();
    for i in 0..40 {
        cold_rows.push(TextEvidenceRecord {
            id: format!("cold_{i}"),
            symbol: "NVDA".into(),
            source: "finnhub".into(),
            published_at: now_ts - i64::from(i) * 600,
            title_or_text: format!("[Reuters] Nvidia story #{i} unique topic word_{i}"),
            url: None,
        });
    }
    let cold =
        compute_news_velocity_stats(&cold_rows, "finnhub", "NVDA", "Nvidia", &[], now_ts, None);
    assert_eq!(cold.status, MetricStatus::Thin);
    assert_eq!(cold.ratio_3d_to_90d_median, None);
    assert_eq!(cold.median_90d_3d_clusters, None);
    assert_eq!(cold.percentile_90d, None);

    // 2. Truncated 90d baseline (periodic 15-day Finnhub cap gaps: bursts only every 15d, empty in between)
    // must be marked Thin / truncated_baseline with velocity stats nulled and no spike flags.
    let topics = [
        "earnings",
        "guidance",
        "supply",
        "china",
        "foundry",
        "packaging",
        "memory",
        "networking",
        "datacenter",
        "gaming",
        "automotive",
        "robotics",
        "software",
        "compiler",
        "driver",
        "antitrust",
        "export",
        "tariff",
        "hyperscaler",
        "inference",
        "training",
        "blackwell",
        "rubin",
        "spectrum",
        "cuda",
    ];
    let verbs = [
        "expands",
        "delays",
        "accelerates",
        "revises",
        "launches",
        "partners",
        "audits",
        "ships",
        "cuts",
        "raises",
        "wins",
        "loses",
        "forecasts",
        "tests",
        "deploys",
        "updates",
        "builds",
        "scales",
        "announces",
        "reviews",
        "blocks",
        "approves",
        "extends",
        "refines",
        "unveils",
    ];
    let subjects = [
        "taiwan",
        "arizona",
        "japan",
        "europe",
        "korea",
        "texas",
        "california",
        "oregon",
        "india",
        "singapore",
        "ireland",
        "israel",
        "canada",
        "mexico",
        "brazil",
        "sweden",
        "germany",
        "france",
        "london",
        "tokyo",
        "seoul",
        "austin",
        "seattle",
        "boston",
        "zurich",
    ];
    let mut trunc_rows = Vec::new();
    for day_offset in [84_i64, 69, 54, 39, 24, 9] {
        for j in 0..25 {
            trunc_rows.push(TextEvidenceRecord {
                id: format!("tr_{day_offset}_{j}"),
                symbol: "NVDA".into(),
                source: "finnhub".into(),
                published_at: now_ts - day_offset * 86_400 - (j as i64) * 120,
                title_or_text: format!(
                    "[Bloomberg] Nvidia {} {} in {}",
                    verbs[j],
                    topics[j],
                    subjects[(j + usize::try_from(day_offset).unwrap()) % subjects.len()]
                ),
                url: None,
            });
        }
    }
    for j in 0..25 {
        trunc_rows.push(TextEvidenceRecord {
            id: format!("cur_{j}"),
            symbol: "NVDA".into(),
            source: "finnhub".into(),
            published_at: now_ts - (j as i64) * 300,
            title_or_text: format!(
                "[Reuters] Nvidia {} {} across {}",
                verbs[j],
                topics[(j + 7) % topics.len()],
                subjects[(j + 13) % subjects.len()]
            ),
            url: None,
        });
    }
    let trunc =
        compute_news_velocity_stats(&trunc_rows, "finnhub", "NVDA", "Nvidia", &[], now_ts, None);
    assert_eq!(trunc.status, MetricStatus::Thin);
    assert_eq!(trunc.confidence_flag.as_deref(), Some("truncated_baseline"));
    assert_eq!(trunc.ratio_3d_to_90d_median, None);
    assert_eq!(trunc.median_90d_3d_clusters, None);
    assert_eq!(trunc.percentile_90d, None);
    assert!(
        trunc
            .reason
            .as_deref()
            .unwrap_or("")
            .contains("truncation gaps")
    );

    let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        news_velocity: Some(&trunc),
        ..EmpiricalFlagInputs::default()
    });
    assert!(!flags.contains(&"news_volume_spike".to_string()));
    assert!(!flags.contains(&"news_narrative_spike_no_catalyst".to_string()));

    // 3. Wikipedia thin history (<30d) nulls ratio_7d_to_90d_median consistently with percentile_90d.
    let short_wiki_rows = synthetic_daily_rows(12);
    let thin_wiki = compute_wiki_stats(&short_wiki_rows, Some("Nvidia".into()), "NVDA", "Nvidia");
    assert_eq!(thin_wiki.status, MetricStatus::Thin);
    assert_eq!(thin_wiki.percentile_90d, None);
    assert_eq!(thin_wiki.ratio_7d_to_90d_median, None);
}

#[test]
fn math_percentile_scale_tolerance_and_news_velocity_zero_median_nulls_ratio() {
    // Scale-safe tie tolerance for large magnitudes (1e9 + 1e-4 should not break exact ULP ties).
    let base = 1_000_000_000.0_f64;
    let ulp_shifted = base + base * 1e-13;
    assert_eq!(
        empirical_percentile(&[base - 10.0, base, base + 10.0], ulp_shifted),
        Some(50.0)
    );
    // Out-of-sample extremes legitimately yield 0.0 and 100.0; non-finite target/empty yield None.
    assert_eq!(empirical_percentile(&[10.0, 20.0, 30.0], 5.0), Some(0.0));
    assert_eq!(empirical_percentile(&[10.0, 20.0, 30.0], 35.0), Some(100.0));
    assert_eq!(empirical_percentile(&[10.0, f64::NAN], f64::NAN), None);

    // Quiet ticker with 35d span where >50% of 3d windows are 0 -> median_90d == 0.0.
    // Must NOT divide by a synthetic median = 1.0 floor.
    let now_ts = Utc
        .with_ymd_and_hms(2026, 12, 6, 16, 0, 0)
        .unwrap()
        .timestamp();
    let mut rows = vec![TextEvidenceRecord {
        id: "old_1".into(),
        symbol: "QUIET".into(),
        source: "finnhub".into(),
        published_at: now_ts - 35 * 86_400,
        title_or_text: "[Reuters] Quiet Corp opens regional warehouse".into(),
        url: None,
    }];
    for i in 0..4 {
        rows.push(TextEvidenceRecord {
            id: format!("cur_{i}"),
            symbol: "QUIET".into(),
            source: "finnhub".into(),
            published_at: now_ts - i * 600,
            title_or_text: format!(
                "[{}] Quiet Corp topic{i} announcement{i}",
                if i % 2 == 0 { "Reuters" } else { "Bloomberg" }
            ),
            url: None,
        });
    }
    let stats =
        compute_news_velocity_stats(&rows, "finnhub", "QUIET", "Quiet Corp", &[], now_ts, None);
    assert_eq!(stats.status, MetricStatus::Ok);
    assert_eq!(stats.median_90d_3d_clusters, Some(0.0));
    assert_eq!(
        stats.ratio_3d_to_90d_median, None,
        "zero 90d median must null ratio instead of dividing by synthetic 1.0"
    );
    assert_eq!(stats.percentile_90d, Some(100.0));
}

#[test]
fn earnings_negative_eps_sign_convention_and_newer_fy_balance_sheet_selection() {
    use crowd_vs_cash::db::repo::EarningsRecord;

    // 1. Negative EPS estimate (-1.00) with narrower actual loss (-0.80) is a +20% BEAT,
    // even if upstream returned a wrong-sign surprise or inverted surprise_pct.
    let rows = vec![
        EarningsRecord {
            symbol: "LOSS".into(),
            period: "2026-09-30".into(),
            record_type: "surprise".into(),
            quarter: Some(3),
            year: Some(2026),
            actual_eps: Some(-0.80),
            estimate_eps: Some(-1.00),
            surprise: Some(-0.20),     // corrupted upstream sign
            surprise_pct: Some(-20.0), // naive (a-e)/e inverted sign
            revenue_estimate: None,
            revenue_actual: None,
            hour: None,
            updated_at: 1_796_300_000,
        },
        // Near-zero estimate ($0.005) must null surprise_pct rather than exploding.
        EarningsRecord {
            symbol: "LOSS".into(),
            period: "2026-06-30".into(),
            record_type: "surprise".into(),
            quarter: Some(2),
            year: Some(2026),
            actual_eps: Some(0.02),
            estimate_eps: Some(0.005),
            surprise: None,
            surprise_pct: Some(300.0),
            revenue_estimate: None,
            revenue_actual: None,
            hour: None,
            updated_at: 1_796_300_000,
        },
    ];
    let st = compute_earnings_stats(&rows, None);
    assert_eq!(st.beats_count, Some(2));
    assert_eq!(st.misses_count, Some(0));
    let tbl = st.recent_surprises.unwrap();
    assert_eq!(
        tbl.cell(&tbl.rows[0], "surprise_usd").unwrap().as_f64(),
        Some(0.2)
    );
    assert_eq!(
        tbl.cell(&tbl.rows[0], "surprise_pct").unwrap().as_f64(),
        Some(20.0)
    );
    assert!(tbl.cell(&tbl.rows[1], "surprise_pct").unwrap().is_null());

    // 2. Newer 10-K FY balance sheet (2026-12-31) must beat stale Q3 (2026-09-30) in valuation,
    // even when rows are passed in ascending order.
    let q3 = SecXbrlQuarterRecord {
        symbol: "NEWFY".into(),
        period_end: "2026-09-30".into(),
        fiscal_period: "Q3".into(),
        form: "10-Q".into(),
        revenue_usd: Some(200.0),
        eps_diluted: Some(1.0),
        operating_income_usd: Some(40.0),
        da_usd: Some(10.0),
        net_income_usd: Some(30.0),
        ocf_usd: Some(50.0),
        capex_usd: Some(10.0),
        buybacks_usd: Some(5.0),
        cash_st_inv_usd: Some(100.0),
        total_debt_usd: Some(50.0),
        equity_usd: Some(400.0),
        diluted_shares: Some(100.0),
        currency: Some("USD".into()),
        filed_date: Some("2026-11-01".into()),
        updated_at: 1,
        ..Default::default()
    };
    let fy_newer = SecXbrlQuarterRecord {
        symbol: "NEWFY".into(),
        period_end: "2026-12-31".into(),
        fiscal_period: "FY".into(),
        form: "10-K".into(),
        revenue_usd: Some(1_000.0),
        eps_diluted: Some(5.0),
        operating_income_usd: Some(250.0),
        da_usd: Some(50.0),
        net_income_usd: Some(200.0),
        ocf_usd: Some(260.0),
        capex_usd: Some(60.0),
        buybacks_usd: Some(40.0),
        cash_st_inv_usd: Some(300.0),
        total_debt_usd: Some(100.0),
        equity_usd: Some(500.0),
        diluted_shares: Some(90.0),
        currency: Some("USD".into()),
        filed_date: Some("2027-02-20".into()),
        updated_at: 1,
        ..Default::default()
    };
    let quote = MarketQuoteRecord {
        symbol: "NEWFY".into(),
        source: "finnhub".into(),
        price: 10.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(1_800_000_000),
        updated_at: 1_800_000_000,
    };
    // Pass Q3 before FY (unsorted) -> must use FY (90 shares * $10 = $900 mcap, cash 300, debt 100 -> EV 700, net cash 22.22%).
    let val = compute_valuation_stats(Some(&quote), None, &[q3, fy_newer]);
    assert_eq!(val.market_cap_usd, Some(900.0));
    assert_eq!(val.enterprise_value_usd, Some(700.0));
    assert_eq!(val.net_cash_pct_mcap, Some(22.22));
    assert_eq!(val.pb, Some(1.8));
}

#[test]
fn insider_clusters_slide_past_lone_early_trade_and_retail_chatter_guards_all_zero_and_90d() {
    let mk_tx = |date: &str, name: &str| InsiderTxRecord {
        accession_no: format!("acc-{date}-{name}"),
        line_idx: 0,
        symbol: "CLST".into(),
        filing_date: date.into(),
        trade_date: date.into(),
        insider_name: name.into(),
        insider_title: "Director".into(),
        tx_code: "P".into(),
        shares: 100.0,
        price: 50.0,
        usd_value: 5_000.0,
        is_10b5_1: false,
        is_corporate_insider: true,
        is_ten_pct_owner: false,
        ownership_type: "D".into(),
        nature_of_ownership: None,
        post_tx_shares: Some(1_000.0),
        rpt_owner_cik: None,
        is_amendment: false,
        pre_tx_shares: None,
        is_plan_flagged: false,
        is_footnote_10b5_1: false,
        is_tax_withholding: false,
        ..Default::default()
    };
    // Lone early trade on Day 0 (Alice), then Day 12 (Alice) + Day 15 (Bob) are 3 days apart -> 1 cluster!
    let txs = [
        mk_tx("2026-01-01", "ALICE"),
        mk_tx("2026-01-13", "ALICE"),
        mk_tx("2026-01-16", "BOB"),
    ];
    let refs: Vec<&InsiderTxRecord> = txs.iter().collect();
    assert_eq!(crowd_vs_cash::stats::count_14d_clusters(&refs), 1);

    // Retail chatter: 120 sync dates with zero mentions must clamp to 90d and return None percentile (not 50.0).
    let base = NaiveDate::from_ymd_opt(2026, 8, 1).unwrap();
    let dates_120: Vec<String> = (0..120)
        .map(|d| (base + Duration::days(d)).format("%Y-%m-%d").to_string())
        .collect();
    let silent = compute_retail_chatter_stats(&[], &dates_120, true);
    assert_eq!(silent.sample_days, 90);
    assert_eq!(silent.percentile_90d, None);
    assert!(
        silent
            .reason
            .as_deref()
            .unwrap_or("")
            .contains("no appearances")
    );
}

#[test]
fn yield_curve_pivot_regimes_net_liquidity_lag_cftc_52w_and_implied_fed_path_edge_cases() {
    use crowd_vs_cash::db::repo::{CftcCotRecord, MacroSeriesObservationRecord};
    use crowd_vs_cash::service::FredSeriesSummary;
    use crowd_vs_cash::sources::polymarket::{MarketSignals, PredictionMarketCandidate};
    use crowd_vs_cash::stats::{
        compute_copper_gold_metric, compute_implied_fed_path_as_of, compute_net_liquidity_series,
        compute_yield_curve_states, evaluate_macro_regime_synthesis,
        merge_cross_venue_macro_markets,
    };

    // 1. Pivot Bull Steepener: 10Y ticks up +5bps while 2Y collapses -40bps (Δspread = +45bps, Δmid = -17.5bps < 0).
    let mk_fred = |id: &str, latest: f64, chg4w: Option<f64>| FredSeriesSummary {
        series_id: id.into(),
        label: id.into(),
        category: "Rates & Credit".into(),
        unit: "%".into(),
        observation_date: "2026-12-04".into(),
        latest_value: latest,
        change_4w: chg4w,
        change_13w: None,
        percentile_52w: None,
        level_band: None,
        ..Default::default()
    };
    let bull_steep_pivot = compute_yield_curve_states(&[
        mk_fred("T10Y2Y", 0.50, Some(0.45)),
        mk_fred("DFII10", 1.90, Some(0.05)),
    ]);
    assert_eq!(bull_steep_pivot[0].regime, "bull_steepening");

    // Pivot Bear Flattener: 10Y dips -5bps while 2Y surges +30bps (Δspread = -35bps, Δmid = +12.5bps > 0).
    let bear_flat_pivot = compute_yield_curve_states(&[
        mk_fred("T10Y2Y", -0.20, Some(-0.35)),
        mk_fred("DFII10", 1.90, Some(-0.05)),
    ]);
    assert_eq!(bear_flat_pivot[0].regime, "bear_flattening");
    assert!(bear_flat_pivot[0].inverted);

    // Missing 4w change must emit "unknown", not "unchanged".
    let missing_curve = compute_yield_curve_states(&[mk_fred("T10Y2Y", 0.25, None)]);
    assert_eq!(missing_curve[0].regime, "unknown");

    // 2. Net Liquidity must NOT pair week t WALCL with stale week t-1 WTREGEN (7 days earlier).
    let walcl = vec![MacroSeriesObservationRecord {
        series_id: "WALCL".into(),
        observation_date: "2026-12-02".into(),
        value: 7000.0,
        fetched_at: 1,
    }];
    let stale_tga = vec![MacroSeriesObservationRecord {
        series_id: "WTREGEN".into(),
        observation_date: "2026-11-25".into(), // 7 days stale!
        value: 800.0,
        fetched_at: 1,
    }];
    let rrp = vec![MacroSeriesObservationRecord {
        series_id: "RRPONTSYD".into(),
        observation_date: "2026-12-02".into(),
        value: 200.0,
        fetched_at: 1,
    }];
    assert!(compute_net_liquidity_series(&walcl, &stale_tga, &rrp).is_empty());

    // 3. CFTC COT enforces 52-week window even when >52 weeks passed, and handles unsorted inputs.
    let base_cot = NaiveDate::from_ymd_opt(2024, 1, 2).unwrap();
    let mut cot_100: Vec<CftcCotRecord> = (0..100)
        .map(|w| CftcCotRecord {
            contract_code: "13874A".into(),
            report_date: (base_cot + Duration::weeks(w))
                .format("%Y-%m-%d")
                .to_string(),
            market_name: "E-MINI S&P 500".into(),
            open_interest: 1_000_000.0,
            noncomm_long: 500_000.0 + w as f64 * 1_000.0,
            noncomm_short: 400_000.0,
            noncomm_net: 100_000.0 + w as f64 * 1_000.0,
            comm_long: None,
            comm_short: None,
            report_type: None,
            fast_money_long: None,
            fast_money_short: None,
            fast_money_net: None,
            slow_money_long: None,
            slow_money_short: None,
            slow_money_net: None,
            updated_at: 1,
        })
        .collect();
    cot_100.reverse(); // Pass descending/unsorted!
    let cot_stats = compute_cftc_cot_stats(&cot_100, "13874A", "E-MINI S&P 500");
    assert_eq!(cot_stats.status, MetricStatus::Ok);
    assert_eq!(cot_stats.sample_weeks, 52); // strict > latest - 364d = 52 trailing weekly points
    assert_eq!(cot_stats.noncomm_net_4w_change_contracts, Some(4_000.0));

    // 4. Implied Fed Path filters expired/past meetings, rejects cumulative annual contracts,
    // normalizes venues independently, and guarantees Cut + Hold + Hike == 100.00 with zero hold.
    let mk_mkt =
        |venue: &str, id: &str, title: &str, prob: f64, vol: Option<f64>, end: &str, cat: &str| {
            PredictionMarketCandidate {
                venue: venue.into(),
                external_id: id.into(),
                title: title.into(),
                yes_prob: Some(prob),
                volume_usd: vol,
                end_date: Some(end.into()),
                url: None,
                matched_query: Some(cat.into()),
                signals: MarketSignals::default(),
                sibling_count: 0,
            }
        };
    let as_of = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(); // Day after Dec 9, 2026 FOMC
    let fed_contracts = vec![
        // Past Dec 2026 FOMC (Dec 9 < Dec 10) -> must be excluded
        mk_mkt(
            "polymarket",
            "dec-cut",
            "Fed cuts rates in December 2026?",
            0.80,
            Some(100_000.0),
            "2026-12-31T23:59:59Z",
            "Rates",
        ),
        mk_mkt(
            "polymarket",
            "dec-hold",
            "Fed no change in December 2026?",
            0.20,
            Some(100_000.0),
            "2026-12-31T23:59:59Z",
            "Rates",
        ),
        // Cumulative annual contract -> must be rejected
        mk_mkt(
            "polymarket",
            "ann-1",
            "How many Fed rate cuts in 2027?",
            0.40,
            Some(500_000.0),
            "2027-12-31T23:59:59Z",
            "Rates",
        ),
        // Upcoming Jan 2027 FOMC: Polymarket complete (sum=1.0), Kalshi single partial contract -> must not distort!
        mk_mkt(
            "polymarket",
            "jan-cut",
            "Fed cuts rates by 25 bps in January 2027?",
            0.12345,
            Some(200_000.0),
            "2027-01-27T19:00:00Z",
            "Rates",
        ),
        mk_mkt(
            "polymarket",
            "jan-hike",
            "Fed rate hike in January 2027?",
            0.87655,
            Some(200_000.0),
            "2027-01-27T19:00:00Z",
            "Rates",
        ),
        // Duplicate of jan-cut -> must be deduplicated
        mk_mkt(
            "polymarket",
            "jan-cut",
            "Fed cuts rates by 25 bps in January 2027?",
            0.12345,
            Some(200_000.0),
            "2027-01-27T19:00:00Z",
            "Rates",
        ),
        // Incomplete single-contract venue -> ignored when complete venue exists
        mk_mkt(
            "kalshi",
            "KXFEDDECISION-27JAN-C25",
            "Fed cuts rates in January 2027?",
            0.12,
            Some(100_000.0),
            "2027-01-27T19:00:00Z",
            "Rates",
        ),
    ];
    let path = compute_implied_fed_path_as_of(&fed_contracts, Some(as_of));
    assert_eq!(path.len(), 1);
    assert_eq!(path[0].meeting, "Jan 2027");
    assert_eq!(
        path[0].hold_prob_pct, 0.0,
        "zero hold bucket must never absorb rounding dust"
    );
    assert!(
        ((path[0].cut_prob_pct + path[0].hold_prob_pct + path[0].hike_prob_pct) - 100.0).abs()
            < 1e-9
    );
    assert_eq!(path[0].contract_count, 2);

    // 5. Cross-venue merge falls back to 50/50 equal weight when one venue's volume is None.
    let poly_one = vec![mk_mkt(
        "polymarket",
        "p1",
        "US Recession in 2027?",
        0.40,
        Some(1_000_000.0),
        "2027-12-31T00:00:00Z",
        "Recession",
    )];
    let kalshi_one = vec![mk_mkt(
        "kalshi",
        "KXRECESSION-27",
        "Will the US enter a recession in 2027?",
        0.20,
        None,
        "2027-12-31T00:00:00Z",
        "Recession",
    )];
    let merged = merge_cross_venue_macro_markets(&poly_one, &kalshi_one);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].consensus_prob_pct, 30.0);
    assert_eq!(merged[0].spread_pp, Some(20.0));

    // 6. Synthesis equity-vs-commodity flag formats RTY properly when SPX is absent (no "SPX 0th pctl"),
    // and Copper/Gold returns "balanced" when spread and percentiles contradict.
    let mk_cot_stat =
        |code: &str, name: &str, pct: f64, pctl: f64| crowd_vs_cash::stats::CftcCotStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-12-01".into()),
            contract_code: code.into(),
            market_name: name.into(),
            open_interest_contracts: Some(500_000.0),
            noncomm_long_contracts: Some(200_000.0),
            noncomm_short_contracts: Some(100_000.0),
            noncomm_net_contracts: Some(100_000.0),
            noncomm_net_pct_oi: Some(pct),
            noncomm_net_4w_change_contracts: None,
            percentile_52w: Some(pctl),
            sample_weeks: 52,
            report_type: None,
            fast_money_label: None,
            slow_money_label: None,
            fast_money_net_contracts: None,
            fast_money_net_pct_oi: None,
            fast_money_percentile_52w: None,
            slow_money_net_contracts: None,
            slow_money_net_pct_oi: None,
            slow_money_percentile_52w: None,
            fast_vs_slow_divergence_pp: None,
            percentile_band: None,
            fast_slow_divergence_elevated: false,
        };
    let cot_rty = vec![
        mk_cot_stat("239742", "E-MINI RUSSELL 2000", 18.0, 91.0),
        mk_cot_stat("085692", "COPPER", 15.0, 18.0),
        mk_cot_stat("088691", "GOLD", 2.0, 82.0),
    ];
    let cg_conflict = compute_copper_gold_metric(&cot_rty, Some(-1.0), Some(2000.0)).unwrap();
    assert_eq!(cg_conflict.price_ratio, None);
    assert_eq!(cg_conflict.stance, crowd_vs_cash::stats::CopperGoldStance::Balanced);

    let synth =
        evaluate_macro_regime_synthesis(&[], &cot_rty, &[], None, &[], &[], Some(&cg_conflict));
    assert!(
        synth
            .divergence_flags
            .iter()
            .any(|f| f.contains("RTY 91st") && !f.contains("SPX 0th"))
    );
}

#[test]
fn review_regressions_fed_path_venues_utc_expiry_2s10s_sofr_stale_shares_and_cftc_bad_date() {
    use crowd_vs_cash::db::repo::CftcCotRecord;
    use crowd_vs_cash::service::FredSeriesSummary;
    use crowd_vs_cash::sources::polymarket::{
        MarketSignals, PredictionMarketCandidate, is_high_signal_macro_market,
    };
    use crowd_vs_cash::stats::{compute_implied_fed_path_as_of, compute_yield_curve_states};

    let mk_mkt = |venue: &str, id: &str, title: &str, prob: f64, vol: f64, end: &str| {
        PredictionMarketCandidate {
            venue: venue.into(),
            external_id: id.into(),
            title: title.into(),
            yes_prob: Some(prob),
            volume_usd: Some(vol),
            end_date: Some(end.into()),
            url: None,
            matched_query: Some("Rates".into()),
            signals: MarketSignals::default(),
            sibling_count: 0,
        }
    };

    // 1. Two single-contract incomplete venues must NOT combine into a fake 100% Cut.
    let partial_only = vec![
        mk_mkt(
            "polymarket",
            "p-cut",
            "Fed cuts rates in June 2027?",
            0.20,
            100_000.0,
            "2027-06-09T19:00:00Z",
        ),
        mk_mkt(
            "kalshi",
            "KXFEDDECISION-27JUN-C25",
            "Fed cuts rates in June 2027?",
            0.25,
            100_000.0,
            "2027-06-09T19:00:00Z",
        ),
    ];
    assert!(compute_implied_fed_path_as_of(&partial_only, None).is_empty());

    // 2. Two complete venues with different overrounds & volumes normalize independently first,
    // Kalshi YYMMM ticker parses without month in title, and non-UTC evening expiry stays open in UTC.
    let as_of = NaiveDate::from_ymd_opt(2027, 3, 17).unwrap();
    let multi_venue = vec![
        // Polymarket: sum = 1.00 (60% cut, 40% hold), volume = 300k
        mk_mkt(
            "polymarket",
            "mar-cut",
            "Fed cuts rates in March 2027?",
            0.60,
            150_000.0,
            "2027-03-16T21:00:00-05:00",
        ),
        mk_mkt(
            "polymarket",
            "mar-hold",
            "Fed no change in March 2027?",
            0.40,
            150_000.0,
            "2027-03-16T21:00:00-05:00",
        ),
        // Kalshi: overround sum = 1.25 (25% -> 20% cut, 100% -> 80% hold), volume = 100k, month from 27MAR ticker
        mk_mkt(
            "kalshi",
            "KXFEDDECISION-27MAR-C25",
            "Fed cuts rates by 25 bps?",
            0.25,
            50_000.0,
            "2027-03-17T19:00:00Z",
        ),
        mk_mkt(
            "kalshi",
            "KXFEDDECISION-27MAR-H0",
            "Fed no change?",
            1.00,
            50_000.0,
            "2027-03-17T19:00:00Z",
        ),
    ];
    let path = compute_implied_fed_path_as_of(&multi_venue, Some(as_of));
    assert_eq!(path.len(), 1);
    assert_eq!(path[0].meeting, "Mar 2027");
    // Equal-weighted across venues: (0.60 + 0.20) / 2 = 40.0% cut, (0.40 + 0.80) / 2 = 60.0% hold.
    assert_eq!(path[0].cut_prob_pct, 40.0);
    assert_eq!(path[0].hold_prob_pct, 60.0);
    assert_eq!(path[0].hike_prob_pct, 0.0);

    // 3. Stale cached `days_to_close` must NOT bypass an expired `end_date`.
    let mut expired = mk_mkt(
        "polymarket",
        "exp",
        "US Fed cuts rates in June 2026?",
        0.5,
        50_000.0,
        "2026-06-17T18:00:00Z",
    );
    expired.signals.days_to_close = Some(5);
    let now_after = chrono::DateTime::parse_from_rfc3339("2026-07-01T00:00:00Z")
        .unwrap()
        .timestamp();
    assert!(!is_high_signal_macro_market(&expired, now_after));

    // 4. Flat SOFR with missing DFII10 must NOT mislabel 2s10s steepening as bear_steepening.
    let mk_fred = |id: &str, latest: f64, chg4w: f64| FredSeriesSummary {
        series_id: id.into(),
        label: id.into(),
        category: "Rates & Credit".into(),
        unit: "%".into(),
        observation_date: "2026-12-04".into(),
        latest_value: latest,
        change_4w: Some(chg4w),
        change_13w: None,
        percentile_52w: None,
        level_band: None,
        ..Default::default()
    };
    let curves = compute_yield_curve_states(&[
        mk_fred("T10Y2Y", 0.50, 0.30),
        mk_fred("T10Y3M", 0.40, 0.30),
        mk_fred("SOFR", 4.30, 0.00),
    ]);
    assert_eq!(curves[0].regime, "steepening");
    assert_eq!(curves[1].regime, "bear_steepening");

    // 5. Valuation must NOT fall back to a 3-year-old share count when recent Q and FY omit shares.
    let make_row = |end: &str, fp: &str, sh: Option<f64>| SecXbrlQuarterRecord {
        symbol: "OLD".into(),
        period_end: end.into(),
        fiscal_period: fp.into(),
        form: if fp == "FY" { "10-K" } else { "10-Q" }.into(),
        revenue_usd: Some(100.0),
        eps_diluted: Some(1.0),
        operating_income_usd: None,
        da_usd: None,
        net_income_usd: Some(10.0),
        ocf_usd: None,
        capex_usd: None,
        buybacks_usd: None,
        cash_st_inv_usd: None,
        total_debt_usd: None,
        equity_usd: None,
        diluted_shares: sh,
        currency: Some("USD".into()),
        filed_date: Some(end.into()),
        updated_at: 1,
        ..Default::default()
    };
    let quote = MarketQuoteRecord {
        symbol: "OLD".into(),
        source: "finnhub".into(),
        price: 100.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(1_800_000_000),
        updated_at: 1_800_000_000,
    };
    let val = compute_valuation_stats(
        Some(&quote),
        None,
        &[
            make_row("2026-09-30", "Q3", None),
            make_row("2025-12-31", "FY", None),
            make_row("2022-12-31", "FY", Some(10.0)),
        ],
    );
    assert_eq!(val.market_cap_usd, None);

    // 6. Malformed CFTC date string must not sort past real ISO dates and hijack `as_of`.
    let cot_rows = vec![
        CftcCotRecord {
            contract_code: "13874A".into(),
            report_date: "2026-12-01".into(),
            market_name: "E-MINI S&P 500".into(),
            open_interest: 1_000_000.0,
            noncomm_long: 500_000.0,
            noncomm_short: 400_000.0,
            noncomm_net: 100_000.0,
            comm_long: None,
            comm_short: None,
            report_type: None,
            fast_money_long: None,
            fast_money_short: None,
            fast_money_net: None,
            slow_money_long: None,
            slow_money_short: None,
            slow_money_net: None,
            updated_at: 1,
        },
        CftcCotRecord {
            contract_code: "13874A".into(),
            report_date: "unknown".into(),
            market_name: "E-MINI S&P 500".into(),
            open_interest: 1.0,
            noncomm_long: 0.0,
            noncomm_short: 0.0,
            noncomm_net: 0.0,
            comm_long: None,
            comm_short: None,
            report_type: None,
            fast_money_long: None,
            fast_money_short: None,
            fast_money_net: None,
            slow_money_long: None,
            slow_money_short: None,
            slow_money_net: None,
            updated_at: 1,
        },
    ];
    let cot = compute_cftc_cot_stats(&cot_rows, "13874A", "E-MINI S&P 500");
    assert_eq!(cot.as_of.as_deref(), Some("2026-12-01"));
    assert_eq!(cot.noncomm_net_contracts, Some(100_000.0));
}

#[test]
fn vix_vix3m_ratio_and_labor_freeze_synthesis_flags_trigger_cleanly() {
    use crowd_vs_cash::db::repo::MacroSeriesObservationRecord;
    use crowd_vs_cash::service::FredSeriesSummary;
    use crowd_vs_cash::stats::{
        DERIVED_VIX_VIX3M_SPEC, compute_vix_vix3m_ratio_series, evaluate_macro_regime_synthesis,
    };

    let obs = |id: &str, date: &str, val: f64| MacroSeriesObservationRecord {
        series_id: id.into(),
        observation_date: date.into(),
        value: val,
        fetched_at: 100,
    };
    let ratio = compute_vix_vix3m_ratio_series(
        &[
            obs("VIXCLS", "2026-12-03", 18.0),
            obs("VIXCLS", "2026-12-04", 26.0),
        ],
        &[
            obs("VIX3M", "2026-12-03", 20.0),
            obs("VIX3M", "2026-12-04", 25.0),
        ],
    );
    assert_eq!(ratio.len(), 2);
    assert_eq!(ratio[0].series_id, DERIVED_VIX_VIX3M_SPEC.id);
    assert_eq!(ratio[0].value, 0.9);
    assert_eq!(ratio[1].value, 1.04);

    let fred = vec![
        FredSeriesSummary {
            series_id: DERIVED_VIX_VIX3M_SPEC.id.into(),
            label: DERIVED_VIX_VIX3M_SPEC.label.into(),
            category: "Volatility".into(),
            unit: "ratio".into(),
            observation_date: "2026-12-04".into(),
            latest_value: 1.04,
            change_4w: Some(0.14),
            change_13w: None,
            percentile_52w: Some(88.0),
            level_band: None,
            ..Default::default()
        },
        FredSeriesSummary {
            series_id: "ICSA".into(),
            label: "Initial Jobless Claims".into(),
            category: "Labor".into(),
            unit: "persons".into(),
            observation_date: "2026-11-28".into(),
            latest_value: 195_000.0,
            change_4w: Some(-5_000.0),
            change_13w: None,
            percentile_52w: Some(15.0),
            level_band: None,
            ..Default::default()
        },
        FredSeriesSummary {
            series_id: "CCSA".into(),
            label: "Continued Jobless Claims".into(),
            category: "Labor".into(),
            unit: "persons".into(),
            observation_date: "2026-11-21".into(),
            latest_value: 1_960_000.0,
            change_4w: Some(45_000.0),
            change_13w: None,
            percentile_52w: Some(85.0),
            level_band: None,
            ..Default::default()
        },
    ];
    let synth = evaluate_macro_regime_synthesis(&fred, &[], &[], None, &[], &[], None);
    assert!(
        synth
            .extreme_flags
            .iter()
            .any(|f| f.contains("VIX / VIX3M term structure inverted (backwardation: 1.04)")),
        "expected backwardation extreme flag, got {:?}",
        synth.extreme_flags
    );
    assert!(
        synth
            .divergence_flags
            .iter()
            .any(|f| f.contains("Labor freeze signal")),
        "expected labor freeze divergence flag, got {:?}",
        synth.divergence_flags
    );
}

#[test]
fn finra_stats_never_fabricate_a_median_or_latest_ratio_from_invalid_rows() {
    // Every stored ratio is non-finite: the series is non-empty but no dated
    // ratio parses. The 90d median and latest pct must be None, never 0%/NaN.
    let mut rows = synthetic_daily_rows(60);
    for r in &mut rows {
        r.finra_short_ratio = Some(f64::NAN);
        r.finra_short_vol = None;
        r.finra_total_vol = None;
    }
    let stats = compute_finra_short_stats(&rows);
    assert_eq!(stats.status, MetricStatus::Thin);
    assert!(
        stats.median_90d_short_pct.is_none(),
        "fabricated median: {:?}",
        stats.median_90d_short_pct
    );
    assert!(
        stats.latest_short_pct.is_none(),
        "non-finite latest ratio leaked: {:?}",
        stats.latest_short_pct
    );
}

#[test]
fn stats_zero_fill_coercions_must_be_annotated() {
    // Invariant: every `unwrap_or(0.0)` / `unwrap_or(0)` / `unwrap_or(1.0)` /
    // `unwrap_or_default()` in src/stats must carry a `// zero-fill: <reason>`
    // annotation within two lines, so silent zero coercion is always a
    // documented decision, never a regression.
    let stats_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/stats");
    let mut unannotated: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(&stats_dir)
        .expect("src/stats readable")
        .flatten()
    {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let body = std::fs::read_to_string(&path).expect("readable");
        let lines: Vec<&str> = body.lines().collect();
        for (idx, line) in lines.iter().enumerate() {
            if !(line.contains(".unwrap_or(0.0)")
                || line.contains(".unwrap_or(0)")
                || line.contains(".unwrap_or(1.0)")
                || line.contains(".unwrap_or_default()"))
            {
                continue;
            }
            let annotated = lines[idx.saturating_sub(2)..=idx]
                .iter()
                .any(|l| l.contains("zero-fill:"));
            if !annotated {
                unannotated.push(format!(
                    "{}:{}",
                    path.file_name().unwrap().to_string_lossy(),
                    idx + 1
                ));
            }
        }
    }
    assert!(
        unannotated.is_empty(),
        "unannotated zero-fill coercions in src/stats:\n{}",
        unannotated.join("\n")
    );
}

#[test]
fn form4_noise_classification_flags_exercise_financed_selling_and_net30d_excludes_noise_codes() {
    use crowd_vs_cash::stats::evaluate_empirical_flags;
    let mk =
        |acc: &str, date: &str, name: &str, code: &str, usd: f64, plan: bool| InsiderTxRecord {
            accession_no: acc.into(),
            line_idx: 0,
            symbol: "NOIZ".into(),
            filing_date: date.into(),
            trade_date: date.into(),
            insider_name: name.into(),
            insider_title: "Chief Executive Officer".into(),
            tx_code: code.into(),
            shares: if usd > 0.0 { usd / 50.0 } else { 100.0 },
            price: 50.0,
            usd_value: usd,
            is_10b5_1: plan,
            is_corporate_insider: true,
            is_ten_pct_owner: false,
            ownership_type: "D".into(),
            nature_of_ownership: None,
            post_tx_shares: Some(10_000.0),
            rpt_owner_cik: None,
            is_amendment: false,
            pre_tx_shares: Some(10_000.0),
            is_plan_flagged: plan,
            is_footnote_10b5_1: false,
            is_tax_withholding: code == "F",
            ..Default::default()
        };

    let txs = vec![
        mk("acc-1", "2026-01-10", "CEO", "M", 250_000.0, false), // option exercise (5,000 sh)
        mk("acc-2", "2026-01-15", "CEO", "S", 300_000.0, false), // within 30d (6,000 sh) -> FIFO capped to 5,000 sh ($250k); before 30d net window
        mk("acc-3", "2026-02-01", "CFO", "S", 150_000.0, false), // conviction sell
        mk("acc-4", "2026-02-10", "CEO", "F", 0.0, false),       // tax withholding noise
        mk("acc-5", "2026-02-15", "CEO", "P", 100_000.0, false), // discretionary buy
        mk("acc-6", "2026-02-16", "CEO", "A", 0.0, false),       // award noise
    ];
    let stats = compute_insider_stats(&txs, true, 40);
    assert_eq!(stats.discretionary_buys.tx_count, 1);
    assert_eq!(stats.other_sells.tx_count, 2);
    assert_eq!(stats.exercise_award_noise_90d_usd, Some(250_000.0));
    assert_eq!(stats.tax_withholding_noise_90d_usd, None);
    assert_eq!(stats.exercise_financed_sells_90d_usd, Some(250_000.0));
    // net_30d (from 2026-02-16) counts only P/S rows: +100_000 (P) - 150_000 (CFO S) = -50_000.
    assert_eq!(stats.net_30d_usd, Some(-50_000.0));

    let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        insiders: Some(&stats),
        ..EmpiricalFlagInputs::default()
    });
    assert!(
        flags
            .iter()
            .any(|f| f == "insider_exercise_financed_selling"),
        "financed sells are 2/3 of discretionary sells and tx_count >= 2: {flags:?}"
    );
    assert!(
        !flags.iter().any(|f| f == "insider_heavy_selling"),
        "one discretionary buy exists so heavy-selling must not fire: {flags:?}"
    );
}

// ---------------------------------------------------------------------------
// Golden XBRL fixtures: five issuer archetypes through the full forensics,
// expectations, and capital engines.
// ---------------------------------------------------------------------------

use crowd_vs_cash::stats::{
    CapitalInput, IssuerClass, compute_capital, compute_expectations, compute_forensics,
    fcf_cagr_5y, sbc_adjusted_fcf_cagr_5y, ttm_fcf_usd, ttm_sbc_adjusted_fcf_usd,
};

fn fixture_rows(name: &str) -> Vec<SecXbrlQuarterRecord> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/xbrl")
        .join(name)
        .join("companyfacts.json");
    let body = std::fs::read_to_string(&path).expect("fixture must exist");
    edgar::parse_xbrl_company_facts_json(&body, "TEST").expect("fixture must parse")
}

#[test]
fn golden_saas_high_sbc_flags_burn_and_dilution() {
    let rows = fixture_rows("saas_high_sbc");
    let stats = compute_forensics(compute_forensics_input(
        &rows,
        IssuerClass::GeneralCorporate,
    ));

    let sbc = match &stats.sbc_fcf {
        MetricValue::Computed { value, .. } => value,
        other => panic!("sbc_fcf must be computed: {other:?}"),
    };
    assert!((sbc.fcf_ttm_usd - 480_000_000.0).abs() < 1.0);
    assert!(
        sbc.sbc_pct_ocf.is_some_and(|pct| pct >= 50.0),
        "sbc/ocf must flag burn: {:?}",
        sbc.sbc_pct_ocf
    );
    assert!(sbc.sbc_pct_revenue >= 15.0);

    let dilution = match &stats.dilution {
        MetricValue::Computed { value, .. } => value,
        other => panic!("dilution must be computed: {other:?}"),
    };
    // The XBRL parser keeps 6 annual rows, so both 3y and 5y share-CAGR windows compute.
    let cagr3 = dilution
        .diluted_share_cagr_3y_pct
        .expect("3y cagr computable from 6 annual rows");
    assert!((cagr3 - 8.13).abs() < 0.2, "cagr3: {cagr3}");
    let cagr5 = dilution
        .diluted_share_cagr_5y_pct
        .expect("5y cagr computable from 6 annual rows");
    assert!((cagr5 - 8.21).abs() < 0.2, "cagr5: {cagr5}");
    assert_eq!(dilution.net_share_change_5y_pct, Some(48.33));
    assert_eq!(dilution.gross_buybacks_5y_usd, Some(850_000_000.0));

    let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        forensics: Some(&stats),
        ..EmpiricalFlagInputs::default()
    });
    assert!(flags.contains(&"high_sbc_burn".to_string()), "{flags:?}");
    assert!(flags.contains(&"chronic_dilution".to_string()), "{flags:?}");
    assert!(
        !flags.contains(&"sloan_accruals_high".to_string()),
        "{flags:?}"
    );
    assert!(
        !flags.contains(&"compounding_moat".to_string()),
        "{flags:?}"
    );

    // TTM FCF from the quarterly window; realized FCF CAGR from annual rows.
    assert!((ttm_fcf_usd(&rows).unwrap() - 480_000_000.0).abs() < 1.0);
    // FY2025 FCF 480M vs FY2020 FCF 190M over the 5-year annual span.
    let hist = fcf_cagr_5y(&rows).unwrap();
    assert!((hist - 0.2037).abs() < 0.005, "fcf cagr: {hist}");

    // Reverse DCF: $12B EV against $480M headline FCF computes, while SBC-adjusted FCF (-$220M)
    // suppresses Reverse DCF as NotApplicable.
    let expectations_headline = compute_expectations(
        Some(12_000_000_000.0),
        ttm_fcf_usd(&rows),
        fcf_cagr_5y(&rows),
        IssuerClass::GeneralCorporate,
        None,
    );
    assert!(expectations_headline.is_computed());
    assert!((ttm_sbc_adjusted_fcf_usd(&rows).unwrap() - (-220_000_000.0)).abs() < 1.0);
    let expectations_sbc_adj = compute_expectations(
        Some(12_000_000_000.0),
        ttm_sbc_adjusted_fcf_usd(&rows),
        sbc_adjusted_fcf_cagr_5y(&rows),
        IssuerClass::GeneralCorporate,
        None,
    );
    assert!(matches!(
        expectations_sbc_adj,
        MetricValue::NotApplicable { ref reason } if reason.contains("not positive")
    ));

    // Capital: waterfall computed; buybacks retired fewer shares than issued
    // historically -> net dilution keeps efficiency Unavailable.
    let capital = compute_capital(capital_input(&rows, IssuerClass::GeneralCorporate, None));
    assert!(capital.waterfall_ttm.is_computed());
    assert!(matches!(
        capital.buyback_efficiency,
        MetricValue::Unavailable { .. }
    ));
    assert!(capital.refinancing.is_computed());
}

#[test]
fn golden_industrial_is_benign_and_shows_buyback_efficiency() {
    let rows = fixture_rows("industrial");
    let stats = compute_forensics(compute_forensics_input(
        &rows,
        IssuerClass::GeneralCorporate,
    ));

    let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        forensics: Some(&stats),
        ..EmpiricalFlagInputs::default()
    });
    assert!(
        flags.is_empty(),
        "industrial archetype must be flag-free: {flags:?}"
    );

    let piotroski = match &stats.piotroski {
        MetricValue::Computed { value, .. } => value.score,
        other => panic!("piotroski must be computed: {other:?}"),
    };
    assert!(piotroski >= 6, "healthy industrial: {piotroski}");

    let sloan = match &stats.sloan_accruals {
        MetricValue::Computed { value, .. } => value.ratio,
        other => panic!("sloan must be computed: {other:?}"),
    };
    assert!(sloan.abs() < 0.10, "sloan accruals: {sloan}");

    // Buyback efficiency: shares retired over the TTM window below the quote.
    let quote = MarketQuoteRecord {
        symbol: "INDS".into(),
        source: "test".into(),
        price: 50.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: None,
        updated_at: 0,
    };
    let capital = compute_capital(capital_input(
        &rows,
        IssuerClass::GeneralCorporate,
        Some(&quote),
    ));
    let efficiency = match &capital.buyback_efficiency {
        MetricValue::Computed { value, .. } => value,
        other => panic!("buyback efficiency must be computed: {other:?}"),
    };
    assert!(efficiency.shares_retired_ttm > 0.0);
    assert!(
        efficiency.efficiency_pct < 100.0,
        "avg repurchase price 200 vs price 50"
    );
}

#[test]
fn golden_retailer_leases_keeps_lease_liability_and_stays_benign() {
    let rows = fixture_rows("retailer_leases");
    let stats = compute_forensics(compute_forensics_input(
        &rows,
        IssuerClass::GeneralCorporate,
    ));

    let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        forensics: Some(&stats),
        ..EmpiricalFlagInputs::default()
    });
    assert!(
        flags.is_empty(),
        "balanced retailer must be flag-free: {flags:?}"
    );

    // Inventory growth tracks revenue growth (no divergence) and the lease
    // liability is carried through the quarter record (asset-heavy retailer).
    let wc = match &stats.working_capital_divergence {
        MetricValue::Computed { value, .. } => value,
        other => panic!("working capital divergence must be computed: {other:?}"),
    };
    let inv_gap = wc
        .inventory_stretch_vs_revenue_pct
        .expect("inventory stretch");
    assert!(inv_gap.abs() < 5.0, "{wc:?}");
    assert!(
        rows.iter()
            .any(|r| r.operating_lease_liability_usd.is_some())
    );

    let capital = compute_capital(capital_input(&rows, IssuerClass::GeneralCorporate, None));
    assert!(capital.waterfall_ttm.is_computed());
    assert!(capital.refinancing.is_computed());
}

#[test]
fn golden_bank_is_not_applicable_across_fcf_frameworks() {
    let rows = fixture_rows("bank");
    let stats = compute_forensics(compute_forensics_input(&rows, IssuerClass::BankOrInsurer));
    macro_rules! assert_na {
        ($metric:expr, $name:expr) => {
            assert!(
                matches!($metric, MetricValue::NotApplicable { .. }),
                concat!($name, " must be NotApplicable for banks: {:?}"),
                $metric
            );
        };
    }
    assert_na!(stats.sbc_fcf, "sbc_fcf");
    assert_na!(stats.sloan_accruals, "sloan_accruals");
    assert_na!(stats.piotroski, "piotroski");
    assert_na!(stats.beneish, "beneish");
    assert_na!(
        stats.working_capital_divergence,
        "working_capital_divergence"
    );
    assert_na!(stats.roic, "roic");

    let expectations = compute_expectations(
        Some(100_000_000_000.0),
        None,
        None,
        IssuerClass::BankOrInsurer,
        None,
    );
    assert!(matches!(expectations, MetricValue::NotApplicable { .. }));

    let capital = compute_capital(capital_input(&rows, IssuerClass::BankOrInsurer, None));
    assert!(matches!(
        capital.waterfall_ttm,
        MetricValue::NotApplicable { .. }
    ));
    assert!(matches!(
        capital.refinancing,
        MetricValue::NotApplicable { .. }
    ));
}

#[test]
fn golden_reit_is_not_applicable_across_fcf_frameworks() {
    let rows = fixture_rows("reit");
    let stats = compute_forensics(compute_forensics_input(&rows, IssuerClass::Reit));
    assert!(matches!(stats.sbc_fcf, MetricValue::NotApplicable { .. }));
    assert!(matches!(stats.piotroski, MetricValue::NotApplicable { .. }));
    assert!(matches!(stats.roic, MetricValue::NotApplicable { .. }));

    let expectations = compute_expectations(Some(10e9), None, None, IssuerClass::Reit, None);
    assert!(matches!(expectations, MetricValue::NotApplicable { .. }));

    let capital = compute_capital(capital_input(&rows, IssuerClass::Reit, None));
    assert!(matches!(
        capital.waterfall_ttm,
        MetricValue::NotApplicable { .. }
    ));
    assert!(matches!(
        capital.refinancing,
        MetricValue::NotApplicable { .. }
    ));
}

fn compute_forensics_input(
    rows: &[SecXbrlQuarterRecord],
    issuer: IssuerClass,
) -> crowd_vs_cash::stats::ForensicsInput<'_> {
    crowd_vs_cash::stats::ForensicsInput {
        rows,
        issuer,
        cik: Some("0000000000"),
        ..Default::default()
    }
}

fn capital_input<'a>(
    rows: &'a [SecXbrlQuarterRecord],
    issuer: IssuerClass,
    quote: Option<&'a MarketQuoteRecord>,
) -> CapitalInput<'a> {
    CapitalInput {
        quote,
        rows,
        issuer,
        cik: Some("0000000000"),
        hy_oas_pct: Some(3.5),
        ig_oas_pct: Some(1.0),
        ..Default::default()
    }
}

#[test]
fn wiki_slug_near_zero_message_states_hypothesis_without_pageview_stats() {
    let (verified, reason) = verify_wiki_slug(
        Some("Nebius Group N.V."),
        "NBIS",
        "Nebius Group N.V.",
        0.0,
        0.29,
    );
    assert!(!verified);
    assert_eq!(
        reason.as_deref(),
        Some(
            "possible redirect or wrong article for slug 'Nebius Group N.V.'; re-link the article with `cvc watch add <SYMBOL> --wiki-slug <SLUG>`"
        )
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "test fixture builder mirrors XBRL row columns"
)]
fn audit_xbrl_row(
    period_end: &str,
    fiscal_period: &str,
    rev: f64,
    ni: f64,
    ocf: f64,
    capex: f64,
    buybacks: f64,
    shares: f64,
) -> SecXbrlQuarterRecord {
    SecXbrlQuarterRecord {
        symbol: "TEST".into(),
        period_end: period_end.into(),
        fiscal_period: fiscal_period.into(),
        form: if fiscal_period == "FY" {
            "10-K"
        } else {
            "10-Q"
        }
        .into(),
        revenue_usd: Some(rev),
        eps_diluted: Some(ni / shares.max(1.0)),
        operating_income_usd: Some(ni * 1.2),
        da_usd: Some(50.0),
        net_income_usd: Some(ni),
        ocf_usd: Some(ocf),
        capex_usd: Some(capex),
        buybacks_usd: Some(buybacks),
        cash_st_inv_usd: Some(100.0),
        total_debt_usd: Some(200.0),
        equity_usd: Some(500.0),
        basic_shares: None,
        diluted_shares: Some(shares),
        tax_expense_usd: None,
        pretax_income_usd: None,
        total_assets_usd: Some(1_000.0),
        current_assets_usd: None,
        current_liabilities_usd: None,
        accounts_receivable_usd: None,
        inventory_usd: None,
        ppe_net_usd: None,
        goodwill_intangibles_usd: None,
        operating_lease_liability_usd: None,
        short_term_debt_usd: None,
        sbc_usd: None,
        interest_expense_usd: None,
        cogs_usd: None,
        sga_usd: None,
        total_liabilities_usd: None,
        dividends_paid_usd: None,
        acquisitions_usd: None,
        debt_repayment_usd: None,
        debt_issuance_usd: None,
        cash_change_usd: None,
        preferred_stock_usd: None,
        minority_interest_usd: None,
        accession_no: Some("0000000000-26-000001".into()),
        fact_provenance_json: None,
        currency: Some("USD".into()),
        filed_date: Some("2026-02-15".into()),
        first_filed_date: None,
        effective_filed_date: String::new(),
        real_estate_gain_on_sale_usd: None,
        repurchased_shares: None,
        commercial_paper_usd: None,
        updated_at: 1,
    }
}

#[test]
fn audit_roic_rejects_missing_debt_cash_and_negative_dic_roiic_and_excludes_leases() {
    let mk_fy = |end: &str,
                 ebit: f64,
                 eq: f64,
                 debt: Option<f64>,
                 cash: Option<f64>,
                 lease: Option<f64>| {
        let mut r = audit_xbrl_row(end, "FY", 10_000.0, 1_000.0, 500.0, 200.0, 50.0, 100.0);
        r.operating_income_usd = Some(ebit);
        r.equity_usd = Some(eq);
        r.total_debt_usd = debt;
        r.cash_st_inv_usd = cash;
        r.operating_lease_liability_usd = lease;
        r
    };

    // 1. Missing total_debt_usd must NOT silently coerce to 0.0 and double ROIC.
    let missing_debt_rows = vec![
        mk_fy("2024-12-31", 100.0, 500.0, None, Some(50.0), None),
        mk_fy("2025-12-31", 120.0, 500.0, None, Some(50.0), None),
    ];
    let f_missing = compute_forensics(compute_forensics_input(
        &missing_debt_rows,
        IssuerClass::GeneralCorporate,
    ));
    assert!(
        matches!(f_missing.roic, MetricValue::Unavailable { .. }),
        "missing debt must yield Unavailable ROIC, not zero-filled IC: {:?}",
        f_missing.roic
    );

    // 2. Operating lease liabilities must NOT depress ROIC when numerator is GAAP EBIT
    // (which already deducted 100% of operating lease expense under ASC 842),
    // and shrinking IC (d_ic < 0) must NOT emit sign-inverted negative roiic.
    let rows = vec![
        mk_fy(
            "2022-12-31",
            100.0,
            1_000.0,
            Some(500.0),
            Some(100.0),
            Some(600.0),
        ),
        mk_fy(
            "2023-12-31",
            120.0,
            950.0,
            Some(450.0),
            Some(100.0),
            Some(600.0),
        ),
        mk_fy(
            "2024-12-31",
            150.0,
            900.0,
            Some(400.0),
            Some(100.0),
            Some(600.0),
        ),
        mk_fy(
            "2025-12-31",
            200.0,
            800.0,
            Some(300.0),
            Some(100.0),
            Some(600.0),
        ),
    ];
    let f = compute_forensics(compute_forensics_input(
        &rows,
        IssuerClass::GeneralCorporate,
    ));
    let roic = match f.roic {
        MetricValue::Computed { value, .. } => value,
        other => panic!("expected computed ROIC: {other:?}"),
    };
    assert_eq!(
        roic.roiic_3y_pct, None,
        "negative delta IC must null roiic rather than emit sign-inverted negative ROIIC"
    );
    let latest_roic = roic.annual.last().unwrap().1;
    assert!(
        latest_roic > 13.0,
        "ASC 842 leases must not inflate IC against GAAP EBIT: got {latest_roic}%"
    );
}

#[test]
fn audit_piotroski_debt_leverage_and_beneish_nan_depi_gmi_guards() {
    let mut prev = audit_xbrl_row("2024-12-31", "FY", 1_000.0, 100.0, 120.0, 20.0, 10.0, 100.0);
    prev.total_assets_usd = Some(1_000.0);
    prev.total_liabilities_usd = Some(500.0);
    prev.total_debt_usd = Some(250.0);
    prev.current_assets_usd = Some(400.0);
    prev.current_liabilities_usd = Some(200.0);
    prev.accounts_receivable_usd = Some(100.0);
    prev.ppe_net_usd = Some(300.0);
    prev.da_usd = Some(30.0);
    prev.cogs_usd = Some(600.0);
    prev.sga_usd = Some(150.0);

    let mut curr = prev.clone();
    curr.period_end = "2025-12-31".into();
    curr.total_debt_usd = Some(150.0);
    curr.total_liabilities_usd = Some(550.0);

    let f = compute_forensics(compute_forensics_input(
        &[prev.clone(), curr.clone()],
        IssuerClass::GeneralCorporate,
    ));
    let pio = match f.piotroski {
        MetricValue::Computed { value, .. } => value,
        other => panic!("piotroski must compute: {other:?}"),
    };
    assert_eq!(
        pio.components.leverage_decreasing,
        Some(true),
        "Piotroski F_ΔLEVER must track financial debt leverage (250->150), not operating liabilities"
    );

    let mut corrupt = curr;
    corrupt.cogs_usd = Some(1_200.0);
    corrupt.da_usd = Some(-300.0);
    corrupt.net_income_usd = Some(f64::NAN);
    let f_bad = compute_forensics(compute_forensics_input(
        &[prev, corrupt],
        IssuerClass::GeneralCorporate,
    ));
    if let MetricValue::Computed { value: p, .. } = f_bad.piotroski {
        assert_eq!(
            p.components.roa_positive, None,
            "NaN net income must yield None, never Some(false)"
        );
    }
    if let MetricValue::Computed { value: b, .. } = f_bad.beneish {
        assert_eq!(
            b.components.gmi, None,
            "negative gross margin must null GMI"
        );
        assert_eq!(b.components.depi, None, "da+ppe==0 must null DEPI");
    }
}

#[test]
fn audit_eps_revisions_filters_by_target_period_and_diff_uses_pp_for_signed_pcts() {
    let snaps = vec![
        EpsEstimateSnapshotRecord {
            symbol: "NVDA".into(),
            target_period: "2026Q1".into(),
            captured_date: "2026-03-01".into(),
            eps_estimate: 1.00,
            revenue_est: None,
        },
        EpsEstimateSnapshotRecord {
            symbol: "NVDA".into(),
            target_period: "2026Q2".into(),
            captured_date: "2026-03-31".into(),
            eps_estimate: 1.50,
            revenue_est: None,
        },
    ];
    let rev = compute_eps_revision_stats(&snaps, Some("2026Q2"));
    assert_eq!(
        rev.rev_30d_pct, None,
        "must not diff 2026Q2 snapshot against a 2026Q1 snapshot: {rev:?}"
    );

    let prev_m = SnapshotMetrics {
        operating_margin_ttm_pct: Some(0.0),
        yoy_revenue_growth_pct: Some(0.10),
        ..Default::default()
    };
    let curr_m = SnapshotMetrics {
        operating_margin_ttm_pct: Some(15.0),
        yoy_revenue_growth_pct: Some(0.11),
        ..Default::default()
    };
    let prev_snap = TickerSnapshot::new(
        "TEST".into(),
        "2026-12-01".into(),
        "2026-12-01T00:00:00Z".into(),
        std::collections::BTreeSet::new(),
        prev_m,
    );
    let curr_snap = TickerSnapshot::new(
        "TEST".into(),
        "2026-12-02".into(),
        "2026-12-02T00:00:00Z".into(),
        std::collections::BTreeSet::new(),
        curr_m,
    );
    let diff = diff_snapshots(&prev_snap, &curr_snap);
    assert!(
        diff.material_metric_moves
            .iter()
            .any(|m| m.metric == "operating_margin_ttm_pct"),
        "0% -> 15% operating margin inflection must be captured: {:?}",
        diff.material_metric_moves
    );
    assert!(
        !diff
            .material_metric_moves
            .iter()
            .any(|m| m.metric == "yoy_revenue_growth_pct"),
        "+0.10% -> +0.11% (1 bp) must not trigger a material move: {:?}",
        diff.material_metric_moves
    );
}

#[test]
fn audit_form4_net30d_excludes_noise_anchor_and_outside_owners_and_fed_path_rejects_single_bucket()
{
    let mk_tx = |date: &str, code: &str, usd: f64, corp: bool, ten_pct: bool| InsiderTxRecord {
        accession_no: format!("acc-{date}-{code}-{corp}"),
        line_idx: 0,
        symbol: "TEST".into(),
        filing_date: date.into(),
        trade_date: date.into(),
        insider_name: if corp { "CEO" } else { "VC FUND" }.into(),
        insider_title: if corp { "CEO" } else { "10% Owner" }.into(),
        tx_code: code.into(),
        shares: 1000.0,
        price: usd / 1000.0,
        usd_value: usd,
        is_10b5_1: false,
        is_corporate_insider: corp,
        is_ten_pct_owner: ten_pct,
        ownership_type: "D".into(),
        nature_of_ownership: None,
        post_tx_shares: Some(10_000.0),
        pre_tx_shares: Some(9_000.0),
        rpt_owner_cik: Some(if corp { "0001" } else { "0002" }.into()),
        is_amendment: false,
        is_plan_flagged: false,
        is_footnote_10b5_1: false,
        is_tax_withholding: code == "F",
        ..Default::default()
    };

    let txs = vec![
        mk_tx("2026-03-01", "P", 5_000_000.0, true, false),
        mk_tx("2026-04-10", "A", 0.0, true, false),
        mk_tx("2026-03-05", "S", 50_000_000.0, false, true),
    ];
    let stats = compute_insider_stats(&txs, true, 60);
    assert_eq!(
        stats.net_30d_window_end.as_deref(),
        Some("2026-03-01"),
        "noise code A must not advance net_30d_window_end past the latest P/S trade"
    );
    assert_eq!(
        stats.net_30d_usd,
        Some(5_000_000.0),
        "net_30d_usd must anchor on corporate open-market P/S trades and exclude outside 10% owners"
    );

    let mk_mkt = |id: &str, title: &str, p: f64| {
        crowd_vs_cash::sources::polymarket::PredictionMarketCandidate {
            venue: "polymarket".into(),
            external_id: id.into(),
            title: title.into(),
            yes_prob: Some(p),
            volume_usd: Some(50_000.0),
            end_date: Some("2027-06-20T18:00:00Z".into()),
            url: None,
            matched_query: None,
            signals: Default::default(),
            sibling_count: 0,
        }
    };
    let single_bucket = vec![
        mk_mkt("c25", "Fed cuts rates by 25 bps in June 2027?", 0.40),
        mk_mkt("c50", "Fed cuts rates by 50 bps in June 2027?", 0.15),
    ];
    assert!(
        crowd_vs_cash::stats::compute_implied_fed_path_as_of(&single_bucket, None).is_empty(),
        "single-bucket (Cut-only) contracts must not hallucinate 100% Cut"
    );
    let overlapping = vec![
        mk_mkt("bin", "Fed cuts rates in June 2027?", 0.60),
        mk_mkt("c25", "Fed cuts rates by 25 bps in June 2027?", 0.50),
        mk_mkt("c50", "Fed cuts rates by 50 bps in June 2027?", 0.10),
        mk_mkt("h0", "Fed no change in June 2027?", 0.35),
        mk_mkt("h25", "Fed hikes rates by 25 bps in June 2027?", 0.05),
    ];
    assert!(
        crowd_vs_cash::stats::compute_implied_fed_path_as_of(&overlapping, None).is_empty(),
        "overlapping binary + ladder contracts (sum=1.60) must be rejected"
    );
}

#[test]
fn audit_catalyst_share_excludes_obituaries_and_wiki_non_company_nulls_log_mad_z_and_macro_diff_march()
 {
    let now_ts = chrono::DateTime::parse_from_rfc3339("2026-12-09T12:00:00Z")
        .unwrap()
        .timestamp();
    let mk_news = |id: &str, days_ago: i64, title: &str| TextEvidenceRecord {
        id: id.into(),
        symbol: "ACME".into(),
        source: "finnhub".into(),
        published_at: now_ts - days_ago * 86_400,
        title_or_text: title.into(),
        url: None,
    };
    let news = vec![
        mk_news(
            "n1",
            0,
            "Acme founder John Smith dies at 84; obituary and funeral tribute",
        ),
        mk_news("n2", 0, "Acme founder passes away after long illness"),
        mk_news("n3", 1, "Acme stock trends on social media today"),
        mk_news("n4", 1, "Analyst upgrades Acme price target to $200"),
    ];
    let nv = compute_news_velocity_stats(&news, "finnhub", "ACME", "Acme", &[], now_ts, None);
    assert_eq!(
        nv.catalyst_share_pct,
        Some(25.0),
        "executive_obituary_cultural must not count toward hard catalyst_share_pct: {nv:?}"
    );

    let mut wiki = crowd_vs_cash::stats::WikiStats {
        status: MetricStatus::Ok,
        reason: None,
        as_of: Some("2026-12-08".into()),
        slug: Some("Apex".into()),
        slug_verified: true,
        sample_days: 90,
        avg_7d_views_per_day: Some(5000.0),
        median_90d_views_per_day: Some(500.0),
        ratio_7d_to_90d_median: Some(10.0),
        percentile_90d: Some(99.0),
        log_z_score: None,
        log_mad_z: Some(5.42),
        spike_context: None,
        percentile_band: None,
        is_possible_redirect: false,
    };
    let audit = crowd_vs_cash::db::repo::WikiSpikeAuditRecord {
        symbol: "APX".into(),
        slug: "Apex".into(),
        updated_at: now_ts,
        is_obituary_or_bio: false,
        is_non_company_page: true,
        has_cultural_edits: false,
        has_financial_edits: false,
        edits_7d: 1,
        detail: None,
    };
    apply_wiki_spike_filter(&mut wiki, Some(&audit), false);
    assert_eq!(wiki.status, MetricStatus::Suspect);
    assert_eq!(
        wiki.log_mad_z, None,
        "Suspect non-company Wikipedia page must null log_mad_z"
    );

    let sahm_spec = *crowd_vs_cash::sources::fred::MACRO_FRED_SERIES
        .iter()
        .find(|s| s.id == "SAHMREALTIME")
        .unwrap();
    let sahm_rows = vec![
        crowd_vs_cash::db::repo::MacroSeriesObservationRecord {
            series_id: "SAHMREALTIME".into(),
            observation_date: "2026-02-01".into(),
            value: 0.20,
            fetched_at: 1,
        },
        crowd_vs_cash::db::repo::MacroSeriesObservationRecord {
            series_id: "SAHMREALTIME".into(),
            observation_date: "2026-03-01".into(),
            value: 0.35,
            fetched_at: 2,
        },
    ];
    let diff = crowd_vs_cash::stats::compute_macro_historical_diff(
        crowd_vs_cash::stats::MacroDiffWindow::Days30,
        NaiveDate::from_ymd_opt(2026, 3, 5).unwrap(),
        &[(sahm_spec, sahm_rows)],
        &[],
    );
    assert!(
        diff.fred_changes
            .iter()
            .any(|c| c.series_id == "SAHMREALTIME"),
        "monthly SAHMREALTIME (28d Feb interval) must not vanish from March 30d diffs: {:?}",
        diff.fred_changes
    );

    let cold_macro_news = vec![
        TextEvidenceRecord {
            id: "m1".into(),
            symbol: "MACRO".into(),
            source: "google_news".into(),
            published_at: now_ts - 3600,
            title_or_text: "Economists warn of recession risk in 2026".into(),
            url: None,
        },
        TextEvidenceRecord {
            id: "m2".into(),
            symbol: "MACRO".into(),
            source: "google_news".into(),
            published_at: now_ts - 7200,
            title_or_text: "Markets debate recession odds after GDP print".into(),
            url: None,
        },
    ];
    let macro_nv = crowd_vs_cash::stats::compute_macro_news_velocity(&cold_macro_news, now_ts);
    assert_eq!(macro_nv.status, MetricStatus::Thin);
    let icsa = crowd_vs_cash::service::FredSeriesSummary {
        series_id: "ICSA".into(),
        label: "Initial Jobless Claims".into(),
        category: "Labor".into(),
        unit: "persons".into(),
        observation_date: "2026-12-05".into(),
        latest_value: 210_000.0,
        change_4w: Some(-5_000.0),
        change_13w: None,
        percentile_52w: Some(25.0),
        level_band: None,
        ..Default::default()
    };
    let synth = crowd_vs_cash::stats::evaluate_macro_regime_synthesis(
        &[icsa],
        &[],
        &[],
        Some(&macro_nv),
        &[],
        &[],
        None,
    );
    assert!(
        !synth
            .divergence_flags
            .iter()
            .any(|f| f.contains("Narrative vs. labor")),
        "Thin cold-start macro news velocity must not trigger Narrative vs. labor divergence: {:?}",
        synth.divergence_flags
    );
}

#[test]
fn audit_flags_negative_equity_pb_leak_and_exercise_financed_no_contradictory_heavy_selling() {
    let quote = MarketQuoteRecord {
        symbol: "TEST".into(),
        source: "finnhub".into(),
        price: 100.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: None,
        updated_at: 1,
    };
    let val_cache = CompanyValuationRecord {
        symbol: "TEST".into(),
        source: "finnhub".into(),
        currency: Some("USD".into()),
        finnhub_industry: Some("Software".into()),
        market_cap_usd: Some(50_000_000_000.0),
        shares_outstanding: Some(500_000_000.0),
        pe_ttm: Some(20.0),
        forward_pe: None,
        pb_annual: Some(8.0),
        equity_p_fcf_ttm: None,
        ev_to_ebitda_ttm: None,
        operating_margin_ttm_pct: None,
        week_52_high: None,
        week_52_low: None,
        series_json: None,
        updated_at: 1,
    };
    let mut row = audit_xbrl_row(
        "2025-12-31",
        "FY",
        5_000_000_000.0,
        500_000_000.0,
        600_000_000.0,
        50_000_000.0,
        0.0,
        100_000_000.0,
    );
    row.equity_usd = Some(-1_000_000_000.0);
    let val = compute_valuation_stats(Some(&quote), Some(&val_cache), &[row]);
    assert_eq!(
        val.pb, None,
        "negative book equity must null P/B even when share_class_or_adr_mismatch was set first"
    );

    let insiders = crowd_vs_cash::stats::InsiderStats {
        status: MetricStatus::Ok,
        reason: None,
        confidence_flag: Some("issuer_cik_verified".into()),
        as_of: Some("2026-12-08".into()),
        latest_accession_no: None,
        latest_edgar_url: None,
        window_days: 90,
        discretionary_buys: crowd_vs_cash::stats::InsiderBucket::default(),
        plan_10b5_1_buys: None,
        plan_10b5_1_sells: crowd_vs_cash::stats::InsiderBucket::default(),
        other_sells: crowd_vs_cash::stats::InsiderBucket {
            tx_count: 3,
            distinct_insiders: 2,
            total_usd: 3_000_000.0,
            cluster_count_14d: 1,
        },
        ten_pct_owner_summary: None,
        skipped_non_issuer_filings: Some(0),
        truncated_by_fetch_cap: Some(false),
        net_30d_usd: Some(-3_000_000.0),
        net_30d_window_end: Some("2026-12-08".into()),
        exercise_financed_sells_90d_usd: Some(2_700_000.0),
        exercise_award_noise_90d_usd: None,
        tax_withholding_noise_90d_usd: None,
        notable_rows: None,
        other_sells_tone: None,
        signal_regime: crowd_vs_cash::stats::InsiderRegime::default(),
        discretionary_cluster_buy_30d: None,
        discretionary_buy_role_weighted_usd: None,
        discretionary_net_30d_usd: None,
        latest_discretionary_sell_date: None,
    };
    let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        insiders: Some(&insiders),
        as_of: Some("2026-12-09"),
        ..EmpiricalFlagInputs::default()
    });
    assert!(
        flags.contains(&"insider_exercise_financed_selling".to_string()),
        "{flags:?}"
    );
    assert!(
        !flags.contains(&"insider_heavy_selling".to_string()),
        "majority exercise-financed selling must suppress contradictory insider_heavy_selling: {flags:?}"
    );
}

#[test]
fn audit_macro_regime_synthesis_staleness_cutoffs() {
    use crowd_vs_cash::service::FredSeriesSummary;
    use crowd_vs_cash::stats::{
        CftcCotStats, CopperGoldMetric, YieldCurveState, evaluate_macro_regime_synthesis_as_of,
    };

    let today = NaiveDate::from_ymd_opt(2026, 5, 2).unwrap();
    let fred_row = |id: &str, label: &str, unit: &str, date: &str, val: f64, pctl: Option<f64>| {
        FredSeriesSummary {
            series_id: id.into(),
            label: label.into(),
            category: "Test".into(),
            unit: unit.into(),
            observation_date: date.into(),
            latest_value: val,
            change_4w: None,
            change_13w: None,
            percentile_52w: pctl,
            level_band: None,
            ..Default::default()
        }
    };
    let cot_row =
        |code: &str, name: &str, date: &str, pctl: f64, fast: f64, slow: f64| CftcCotStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some(date.into()),
            contract_code: code.into(),
            market_name: name.into(),
            open_interest_contracts: Some(100_000.0),
            noncomm_long_contracts: Some(55_000.0),
            noncomm_short_contracts: Some(45_000.0),
            noncomm_net_contracts: Some(10_000.0),
            noncomm_net_pct_oi: Some(15.0),
            noncomm_net_4w_change_contracts: None,
            percentile_52w: Some(pctl),
            sample_weeks: 52,
            report_type: Some("tff".into()),
            fast_money_label: Some("Leveraged Money".into()),
            fast_money_net_contracts: Some(10_000.0),
            fast_money_net_pct_oi: Some(fast),
            fast_money_percentile_52w: Some(90.0),
            slow_money_label: Some("Asset Managers".into()),
            slow_money_net_contracts: Some(-10_000.0),
            slow_money_net_pct_oi: Some(slow),
            slow_money_percentile_52w: Some(10.0),
            fast_vs_slow_divergence_pp: Some(fast - slow),
            percentile_band: None,
            fast_slow_divergence_elevated: false,
        };

    // Case 1: Stale daily VIX/HY OAS/2s10s, stale weekly ICSA, stale monthly Sahm (90d), stale COT (35d),
    // paired with fresh CCSA (12d native lag) and fresh SOFR-IORB (2d).
    let fred_stale = vec![
        fred_row(
            "VIXCLS",
            "Spot VIX",
            "index",
            "2026-03-15",
            35.0,
            Some(95.0),
        ),
        fred_row(
            "BAMLH0A0HYM2",
            "US High Yield OAS",
            "%",
            "2026-03-20",
            2.8,
            Some(5.0),
        ),
        fred_row(
            "DERIVED_SOFR_IORB_BPS",
            "SOFR-IORB",
            "bps",
            "2026-04-30",
            14.0,
            Some(92.0),
        ),
        fred_row("T10Y2Y", "10Y-2Y", "%", "2026-03-20", -0.20, Some(15.0)),
        fred_row(
            "ICSA",
            "Initial Claims",
            "persons",
            "2026-03-25",
            200_000.0,
            Some(20.0),
        ),
        fred_row(
            "CCSA",
            "Continued Claims",
            "persons",
            "2026-04-20",
            1_950_000.0,
            Some(92.0),
        ),
        fred_row(
            "SAHMREALTIME",
            "Sahm Rule",
            "pp",
            "2026-02-01",
            0.60,
            Some(95.0),
        ),
    ];
    let cot_stale = vec![
        cot_row("13874A", "E-MINI S&P 500", "2026-03-24", 95.0, 20.0, -20.0),
        cot_row("085692", "COPPER", "2026-03-24", 10.0, -15.0, 15.0),
        cot_row("088691", "GOLD", "2026-03-24", 85.0, 15.0, -15.0),
        cot_row("1170E1", "VIX FUTURES", "2026-03-24", 15.0, -15.0, 15.0),
    ];
    let curves = vec![YieldCurveState {
        curve: "2s10s".into(),
        series_id: "T10Y2Y".into(),
        latest_spread_pct: -0.20,
        change_4w_pp: Some(-0.10),
        inverted: true,
        regime: "bear_flattening".into(),
        regime_label: "Bear flattening".into(),
    }];
    let cg = CopperGoldMetric {
        copper_net_pct_oi: Some(-15.0),
        gold_net_pct_oi: Some(25.0),
        positioning_spread_pp: Some(-40.0),
        copper_percentile_52w: Some(10.0),
        gold_percentile_52w: Some(85.0),
        price_ratio: None,
        stance: crowd_vs_cash::stats::CopperGoldStance::FearFavored,
        summary: "Copper washed out vs Gold crowded".into(),
    };

    let synth = evaluate_macro_regime_synthesis_as_of(
        &fred_stale,
        &cot_stale,
        &[],
        None,
        &[],
        &curves,
        Some(&cg),
        Some(today),
    );
    assert!(
        !synth
            .extreme_flags
            .iter()
            .any(|f| f.contains("Spot VIX") || f.contains("Sahm Rule") || f.contains("COT ")),
        "stale daily VIX, 90d Sahm, and 39d COT must not fire extreme flags: {:?}",
        synth.extreme_flags
    );
    assert!(
        synth
            .extreme_flags
            .iter()
            .any(|f| f.contains("Continued Claims"))
            && synth.extreme_flags.iter().any(|f| f.contains("SOFR-IORB")),
        "fresh CCSA (12d lag) and SOFR-IORB (2d lag) must still fire extremes: {:?}",
        synth.extreme_flags
    );
    assert!(
        synth.divergence_flags.is_empty(),
        "stale FRED/COT legs must suppress all cross-source divergences: {:?}",
        synth.divergence_flags
    );
    assert!(
        !synth
            .banner_lines
            .iter()
            .any(|l| l.starts_with("Yield Curve") || l.starts_with("Growth vs. Fear")),
        "stale T10Y2Y and Copper/Gold COT must be omitted from synthesis banner: {:?}",
        synth.banner_lines
    );

    // Case 2: Normal monthly lag on SAHMREALTIME (62d old on May 2 = Mar 1) and normal weekly lag on COT (10d) MUST fire.
    let fred_fresh_sahm = vec![fred_row(
        "SAHMREALTIME",
        "Sahm Rule",
        "pp",
        "2026-03-01",
        0.55,
        Some(95.0),
    )];
    let cot_fresh = vec![cot_row(
        "13874A",
        "E-MINI S&P 500",
        "2026-04-22",
        95.0,
        20.0,
        -20.0,
    )];
    let synth_fresh = evaluate_macro_regime_synthesis_as_of(
        &fred_fresh_sahm,
        &cot_fresh,
        &[],
        None,
        &[],
        &[],
        None,
        Some(today),
    );
    assert!(
        synth_fresh
            .extreme_flags
            .iter()
            .any(|f| f.contains("Sahm Rule")),
        "normal 62d monthly Sahm lag must NOT be falsely rejected as stale: {:?}",
        synth_fresh.extreme_flags
    );
    assert!(
        synth_fresh.extreme_flags.iter().any(|f| f.contains("COT ")),
        "normal 10d weekly COT lag must still fire extremes: {:?}",
        synth_fresh.extreme_flags
    );
}

#[test]
fn capital_preservation_buyback_mirage_and_refinancing_cliff_archetype_invariants() {
    use crowd_vs_cash::stats::{ForensicsInput, RefinancingRateBasis, compute_refinancing_cliff};

    // 1. saas_high_sbc fixture: gross buybacks fail to shrink diluted shares due to SBC -> buyback_mirage.
    let saas_rows = fixture_rows("saas_high_sbc");
    let saas_forensics = compute_forensics(compute_forensics_input(
        &saas_rows,
        IssuerClass::GeneralCorporate,
    ));
    let saas_capital = compute_capital(CapitalInput {
        quote: None,
        rows: &saas_rows,
        issuer: IssuerClass::GeneralCorporate,
        cik: None,
        hy_oas_pct: None,
        ig_oas_pct: None,
        market_cap_usd: Some(50_000_000_000.0),
        daily_prices: &[],
    });
    let saas_sy = match &saas_capital.shareholder_yield {
        MetricValue::Computed { value, .. } => value,
        other => panic!("expected computed shareholder_yield for saas_high_sbc: {other:?}"),
    };
    assert!(
        saas_sy.buyback_mirage,
        "expected buyback_mirage on saas_high_sbc: {saas_sy:?}"
    );
    let saas_flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        forensics: Some(&saas_forensics),
        capital: Some(&saas_capital),
        ..EmpiricalFlagInputs::default()
    });
    assert!(
        saas_flags.contains(&"buyback_mirage".to_string()),
        "flags: {saas_flags:?}"
    );

    // 2. reit fixture: REIT routes payout coverage through FFO proxy and NEVER triggers industrial-FCF uncovered_payout.
    let mut reit_rows = fixture_rows("reit");
    // Even with modest positive OCF and large CapEx so industrial FCF (OCF - CapEx) would look negative,
    // high D&A keeps FFO (Net Income + D&A) above dividends.
    if let Some(latest_fy) = reit_rows.iter_mut().find(|r| r.fiscal_period == "FY") {
        latest_fy.ocf_usd = Some(100_000_000.0);
        latest_fy.capex_usd = Some(250_000_000.0);
        latest_fy.net_income_usd = Some(150_000_000.0);
        latest_fy.da_usd = Some(300_000_000.0);
        latest_fy.dividends_paid_usd = Some(300_000_000.0);
    }
    let reit_forensics = compute_forensics(compute_forensics_input(&reit_rows, IssuerClass::Reit));
    let reit_capital = compute_capital(CapitalInput {
        quote: None,
        rows: &reit_rows,
        issuer: IssuerClass::Reit,
        cik: None,
        hy_oas_pct: None,
        ig_oas_pct: None,
        market_cap_usd: Some(20_000_000_000.0),
        daily_prices: &[],
    });
    let reit_sy = match &reit_capital.shareholder_yield {
        MetricValue::Computed { value, .. } => value,
        other => panic!("expected computed shareholder_yield for REIT: {other:?}"),
    };
    assert!(
        !reit_sy.uncovered_payout,
        "REIT FFO covers dividend: {reit_sy:?}"
    );
    let reit_flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        forensics: Some(&reit_forensics),
        capital: Some(&reit_capital),
        ..EmpiricalFlagInputs::default()
    });
    assert!(
        !reit_flags.contains(&"uncovered_payout".to_string()),
        "REIT must not trigger industrial-FCF uncovered_payout: {reit_flags:?}"
    );

    // 3. bank fixture: RefinancingCliff & FCF shareholder_yield are explicitly NotApplicable for banks.
    let bank_rows = fixture_rows("bank");
    let bank_forensics = compute_forensics(compute_forensics_input(
        &bank_rows,
        IssuerClass::BankOrInsurer,
    ));
    let bank_capital = compute_capital(CapitalInput {
        quote: None,
        rows: &bank_rows,
        issuer: IssuerClass::BankOrInsurer,
        cik: None,
        hy_oas_pct: Some(4.5),
        ig_oas_pct: Some(1.5),
        market_cap_usd: Some(100_000_000_000.0),
        daily_prices: &[],
    });
    assert!(matches!(
        bank_forensics.refinancing_cliff,
        MetricValue::NotApplicable { .. }
    ));
    assert!(matches!(
        bank_capital.shareholder_yield,
        MetricValue::NotApplicable { .. }
    ));
    let bank_flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        forensics: Some(&bank_forensics),
        capital: Some(&bank_capital),
        ..EmpiricalFlagInputs::default()
    });
    assert!(!bank_flags.contains(&"refinancing_cliff".to_string()));

    // 4. Synthetic low-coupon / high-short-term-debt industrial triggers RefinancingCliff under higher rates.
    let synth_refi_rows: Vec<SecXbrlQuarterRecord> =
        ["2025-03-31", "2025-06-30", "2025-09-30", "2025-12-31"]
            .into_iter()
            .map(|end| {
                let mut r = audit_xbrl_row(
                    end,
                    "Q",
                    500_000_000.0,
                    40_000_000.0,
                    20_000_000.0,
                    5_000_000.0,
                    0.0,
                    100_000_000.0,
                );
                r.operating_income_usd = Some(13_000_000.0); // 52M TTM EBIT -> 2.6x trailing coverage
                r.interest_expense_usd = Some(5_000_000.0); // 20M TTM interest -> 2.0% effective cost on 1B debt
                r.total_debt_usd = Some(1_000_000_000.0);
                r.short_term_debt_usd = Some(600_000_000.0);
                r.cash_st_inv_usd = Some(100_000_000.0); // net debt > 0
                r
            })
            .collect();
    let synth_forensics = compute_forensics(ForensicsInput {
        rows: &synth_refi_rows,
        issuer: IssuerClass::GeneralCorporate,
        cik: None,
        benchmark_5y_treasury_pct: Some(4.5),
        ig_oas_pct: Some(1.5),
        hy_oas_pct: Some(4.5),
        acute_events: &[],
        as_of_date: None,
        ..Default::default()
    });
    let cliff = match &synth_forensics.refinancing_cliff {
        MetricValue::Computed { value, .. } => value,
        other => panic!("expected computed refinancing_cliff: {other:?}"),
    };
    assert_eq!(
        cliff.benchmark_rate_basis,
        RefinancingRateBasis::LiveTreasuryAndCreditSpread
    );
    assert!(!cliff.used_fallback_rate);
    assert!(cliff.trailing_interest_coverage_x >= 2.5);
    assert!(cliff.pro_forma_interest_coverage_x < 1.75);
    assert!(cliff.refinancing_cliff);
    let synth_flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        forensics: Some(&synth_forensics),
        ..EmpiricalFlagInputs::default()
    });
    assert!(synth_flags.contains(&"refinancing_cliff".to_string()));

    // 5. retailer_leases excludes ASC 842 operating lease liabilities from financial debt.
    let mut lease_rows = fixture_rows("retailer_leases");
    if let Some(last) = lease_rows.iter_mut().find(|r| r.fiscal_period == "FY")
        && last.short_term_debt_usd.is_none()
    {
        last.short_term_debt_usd = Some(100_000_000.0);
    }
    let lease_cliff = compute_refinancing_cliff(ForensicsInput {
        rows: &lease_rows,
        issuer: IssuerClass::GeneralCorporate,
        cik: None,
        benchmark_5y_treasury_pct: Some(4.25),
        ig_oas_pct: Some(1.5),
        hy_oas_pct: Some(4.25),
        acute_events: &[],
        as_of_date: None,
        ..Default::default()
    });
    if let MetricValue::Computed { value, .. } = lease_cliff {
        assert!(value.retailer_leases_adjusted);
        assert!(value.operating_leases_excluded_usd.is_some());
    }
}

#[test]
fn filing_diff_modal_hardening_ranks_above_boilerplate_rollforward() {
    let prev = FilingText {
        accession_no: "0001-24-000001".to_string(),
        filing_date: "2024-02-20".to_string(),
        report_date: None,
        lines: vec![
            "ITEM 1A. RISK FACTORS".to_string(),
            "Customer demand fluctuations may adversely affect our operating liquidity and store cash flows in future quarters.".to_string(),
            "ITEM 2. PROPERTIES".to_string(),
            "ITEM 7. MANAGEMENT'S DISCUSSION AND ANALYSIS".to_string(),
            "Page 1".to_string(),
            "During the fiscal year ended December 31, 2023, we operated 100 retail facilities across North America.".to_string(),
            "ITEM 8. FINANCIAL STATEMENTS".to_string(),
        ],
    };
    let curr = FilingText {
        accession_no: "0001-25-000001".to_string(),
        filing_date: "2025-02-20".to_string(),
        report_date: None,
        lines: vec![
            "ITEM 1A. RISK FACTORS".to_string(),
            "Customer demand fluctuations have adversely affected our operating liquidity and caused a covenant default event.".to_string(),
            "ITEM 2. PROPERTIES".to_string(),
            "ITEM 7. MANAGEMENT'S DISCUSSION AND ANALYSIS".to_string(),
            "Page 2".to_string(),
            "During the fiscal year ended December 31, 2024, we operated 100 retail facilities across North America.".to_string(),
            "ITEM 8. FINANCIAL STATEMENTS".to_string(),
        ],
    };

    let diffs =
        compute_filing_text_diffs("TEST", "10-K", ANNUAL_REPORT_SECTIONS, &curr, Some(&prev));
    let risk_row = diffs
        .iter()
        .find(|d| d.item_code == "risk_factors")
        .expect("risk_factors diff present");
    let mda_score = diffs
        .iter()
        .find(|d| d.item_code == "mda")
        .map_or(0.0, |d| d.priority_score);

    assert!(risk_row.modal_hardening_count >= 1);
    assert!(
        risk_row.priority_score > mda_score,
        "modal hardening in Item 1A ({}) must outrank date roll-forward in MD&A ({})",
        risk_row.priority_score,
        mda_score
    );
    assert_eq!(diffs[0].item_code, "risk_factors");
    let excerpt = risk_row
        .thesis_drift_excerpt
        .as_deref()
        .or(risk_row.excerpt.as_deref())
        .unwrap_or("");
    assert!(excerpt.contains("have adversely affected"), "{excerpt}");
}

#[test]
fn filing_diff_preserves_may_modal_and_ranks_maturity_pull_forward() {
    assert_eq!(
        strip_date_rollforwards("Supply disruptions may adversely affect revenue."),
        "supply disruptions may adversely affect revenue"
    );
    assert_eq!(
        strip_date_rollforwards("For the period ended May 15, 2025 in FY2024."),
        "for the period ended <MONTH> 15 <YEAR> in <FY>"
    );

    let prev = FilingText {
        accession_no: "0001-24-000001".to_string(),
        filing_date: "2024-02-20".to_string(),
        report_date: None,
        lines: vec![
            "DEBT AND CREDIT FACILITIES".to_string(),
            "Our $500 million senior credit facility matures in December 2028 with a 4.5x leverage cap.".to_string(),
            "ITEM 8. FINANCIAL STATEMENTS".to_string(),
        ],
    };
    let curr = FilingText {
        accession_no: "0001-25-000001".to_string(),
        filing_date: "2025-02-20".to_string(),
        report_date: None,
        lines: vec![
            "DEBT AND CREDIT FACILITIES".to_string(),
            "Our $500 million senior credit facility matures in June 2026 with a 4.5x leverage cap.".to_string(),
            "ITEM 8. FINANCIAL STATEMENTS".to_string(),
        ],
    };

    let diffs =
        compute_filing_text_diffs("TEST", "10-K", ANNUAL_REPORT_SECTIONS, &curr, Some(&prev));
    let debt_row = diffs
        .iter()
        .find(|d| d.item_code == "debt_covenants")
        .expect("debt_covenants diff present");
    assert!(
        debt_row.priority_score > 10.0,
        "maturity year pull-forward must not be demoted to 0.05 (score={})",
        debt_row.priority_score
    );
    assert!(
        debt_row
            .thesis_drift_excerpt
            .as_deref()
            .is_some_and(|e| e.contains("matures in June 2026")),
        "{:?}",
        debt_row.thesis_drift_excerpt
    );

    // "may adversely affect" -> "has adversely affected" still triggers modal hardening after "may" fix
    assert!(detect_modal_hardening(
        "Macro trends may adversely affect demand.",
        "Macro trends have adversely affected demand."
    ));
}

#[test]
fn prediction_market_liquidity_floor_and_narrative_only_excluded_from_scan_flags() {
    let make_mkt =
        |basis: LinkBasis, vol: Option<f64>, liq: Option<f64>, oi: Option<f64>, delta: f64| {
            LinkedMarketStats {
                venue: "polymarket".into(),
                external_id: "pm-1".into(),
                title: "Earnings catalyst".into(),
                relation: "bullish".into(),
                yes_prob_pct: Some(55.0),
                delta_24h_pp: Some(delta / 2.0),
                delta_7d_pp: Some(delta),
                delta_14d_pp: Some(delta),
                volume_usd: vol,
                spread_pp: Some(2.0),
                link_basis: basis,
                liquidity_usd: liq,
                open_interest_usd: oi,
                thin_or_context_only: false,
                as_of_utc: Some("2026-12-04T08:00:00Z".into()),
                url: Some("https://polymarket.com/event/test".into()),
            }
        };

    // Below $10,000 floor ($9,999.99) -> Thin, max_abs_delta_7d_pp == None, no odds_sharp_move
    let thin = compute_prediction_markets_stats(&[make_mkt(
        LinkBasis::DirectSettlement,
        Some(9_999.99),
        None,
        None,
        25.0,
    )]);
    assert_eq!(thin.status, MetricStatus::Thin);
    assert_eq!(thin.max_abs_delta_7d_pp, None);
    let thin_tbl = thin.contracts.as_ref().unwrap();
    assert_eq!(
        thin_tbl
            .cell(&thin_tbl.rows[0], "thin_or_context_only")
            .and_then(|v| v.as_bool()),
        Some(true)
    );
    let thin_flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        prediction_markets: Some(&thin),
        ..EmpiricalFlagInputs::default()
    });
    assert!(!thin_flags.contains(&"odds_sharp_move".to_string()));

    // NarrativeOnly even with $1M volume -> Thin, max_abs_delta_7d_pp == None, no odds_sharp_move
    let narrative = compute_prediction_markets_stats(&[make_mkt(
        LinkBasis::NarrativeOnly,
        Some(1_000_000.0),
        Some(500_000.0),
        Some(250_000.0),
        30.0,
    )]);
    assert_eq!(narrative.status, MetricStatus::Thin);
    assert_eq!(narrative.max_abs_delta_7d_pp, None);
    let narr_tbl = narrative.contracts.as_ref().unwrap();
    assert_eq!(narr_tbl.rows.len(), 1);
    assert_eq!(
        narr_tbl
            .cell(&narr_tbl.rows[0], "thin_or_context_only")
            .and_then(|v| v.as_bool()),
        Some(true)
    );
    let narr_flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        prediction_markets: Some(&narrative),
        ..EmpiricalFlagInputs::default()
    });
    assert!(!narr_flags.contains(&"odds_sharp_move".to_string()));

    // DirectSettlement meeting $10,000 liquidity_usd -> Ok, triggers odds_sharp_move
    let liquid = compute_prediction_markets_stats(&[make_mkt(
        LinkBasis::DirectSettlement,
        Some(2_000.0),
        Some(10_000.0),
        None,
        25.0,
    )]);
    assert_eq!(liquid.status, MetricStatus::Ok);
    assert_eq!(liquid.max_abs_delta_7d_pp, Some(25.0));
    let liq_tbl = liquid.contracts.as_ref().unwrap();
    assert_eq!(
        liq_tbl
            .cell(&liq_tbl.rows[0], "thin_or_context_only")
            .and_then(|v| v.as_bool()),
        Some(false)
    );
    let liq_flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        prediction_markets: Some(&liquid),
        ..EmpiricalFlagInputs::default()
    });
    assert!(liq_flags.contains(&"odds_sharp_move".to_string()));
}

#[test]
fn contrarian_neglect_and_crowded_value_trap_are_strictly_mutually_exclusive() {
    use crowd_vs_cash::db::repo::{SecAcuteEventKind, SecAcuteEventRecord};
    use crowd_vs_cash::stats::{
        BuybackEfficiency, CapitalStats, DiscretionaryClusterBuy30d, InsiderBucket, InsiderRegime,
        NetShareholderYield, PiotroskiComponents, PiotroskiProfile, RefinancingStress,
        RefinancingTier, RoicProfile, SbcFcfProfile, SloanProfile,
    };

    let base_val = |compressed: bool, week_high: Option<f64>| ValuationStats {
        status: MetricStatus::Ok,
        reason: None,
        as_of: Some("2026-12-01".into()),
        sources: vec!["sec_xbrl".into()],
        confidence_flag: None,
        market_cap_usd: Some(1_000_000_000.0),
        enterprise_value_usd: None,
        pe_ttm: Some(if compressed { 8.0 } else { 35.0 }),
        pe_ttm_5y_median: Some(18.0),
        pe_ttm_5y_pctl: Some(if compressed { 12.0 } else { 85.0 }),
        forward_pe: None,
        pb: None,
        pb_5y_median: None,
        pb_5y_pctl: None,
        ev_ebitda: None,
        ev_ebitda_5y_median: None,
        ev_ebitda_5y_pctl: None,
        fcf_yield_pct: Some(8.0),
        operating_margin_ttm_pct: Some(15.0),
        net_cash_pct_mcap: None,
        gross_buyback_yield_pct: None,
        net_diluted_share_chg_yoy_pct: None,
        week_52_high_usd: week_high,
        week_52_low_usd: None,
        ev_components: None,
        fcf_yield_basis: None,
        suppressed_multiples: Vec::new(),
        pe_5y_band: None,
        pb_5y_band: None,
        ev_ebitda_5y_band: None,
        fcf_yield_tone: None,
        buyback_yield_tone: None,
        pe_suppression_reason: None,
        earnings_yield_ttm_pct: None,
        pe_ttm_display: None,
        forward_earnings_yield_pct: None,
        forward_pe_display: None,
        valuation_history_basis: None,
        pit_history_null_reason: None,
    };
    let base_forensics = |deteriorating: bool| ForensicsStats {
        issuer_class: IssuerClass::GeneralCorporate,
        sbc_fcf: MetricValue::computed(
            SbcFcfProfile {
                ocf_ttm_usd: 100.0,
                capex_ttm_usd: 10.0,
                sbc_ttm_usd: 5.0,
                revenue_ttm_usd: 500.0,
                fcf_ttm_usd: 90.0,
                sbc_adjusted_fcf_ttm_usd: 85.0,
                sbc_pct_ocf: Some(5.0),
                sbc_pct_revenue: 1.0,
                confidence_flags: Vec::new(),
                period_basis: crowd_vs_cash::stats::PeriodBasis::Ttm4Q,
                fcf_negative: false,
            },
            None,
        ),
        dilution: MetricValue::unavailable(&["diluted_shares"]),
        sloan_accruals: MetricValue::computed(
            SloanProfile {
                ratio: if deteriorating { 0.15 } else { -0.025 },
                net_income_usd: 80.0,
                ocf_usd: if deteriorating { 10.0 } else { 90.0 },
                avg_total_assets_usd: 400.0,
                ratio_pct: if deteriorating { 15.0 } else { -2.5 },
                period_label: Some("FY".to_string()),
                band: Default::default(),
            },
            None,
        ),
        piotroski: MetricValue::computed(
            PiotroskiProfile {
                score: if deteriorating { 2 } else { 7 },
                available_components: 9,
                components: PiotroskiComponents::default(),
                latest_period_end: "2026-09-30".into(),
                prior_period_end: "2025-09-30".into(),
                is_weak: deteriorating,
            },
            None,
        ),
        beneish: MetricValue::unavailable(&["receivables"]),
        working_capital_divergence: MetricValue::unavailable(&["ar"]),
        roic: MetricValue::computed(
            RoicProfile {
                annual: vec![("2025".into(), 13.0)],
                roic_5y_median_pct: Some(13.0),
                roiic_3y_pct: None,
                roiic_5y_pct: None,
                note: String::new(),
                is_compounding_moat: false,
            },
            None,
        ),
        refinancing_cliff: MetricValue::unavailable(&["debt"]),
        balance_sheet_delta: MetricValue::unavailable(&["total_debt"]),
        acute_sec_shocks_90d: Vec::new(),
        acute_sec_events_90d: Vec::new(),
    };

    for &compressed in &[false, true] {
        for &drawdown in &[false, true] {
            for retail_mode in [0u8, 1, 2] {
                for forensics_mode in [0u8, 1, 2] {
                    for eps_mode in [0u8, 1, 2] {
                        for insider_mode in [0u8, 1, 2, 3] {
                            for acute_mode in [0u8, 1, 2, 3] {
                                let val = base_val(compressed, Some(100.0));
                                let quote = MarketQuoteStats {
                                    status: MetricStatus::Ok,
                                    reason: None,
                                    as_of: Some("2026-12-01".into()),
                                    source: Some("finnhub".into()),
                                    price_usd: Some(if drawdown { 75.0 } else { 95.0 }),
                                    change_usd: None,
                                    change_pct: None,
                                    high_usd: None,
                                    low_usd: None,
                                    open_usd: None,
                                    prev_close_usd: None,
                                };
                                let chatter = RetailChatterStats {
                                    status: MetricStatus::Ok,
                                    reason: None,
                                    as_of: Some("2026-12-01".into()),
                                    source: Some("apewisdom".into()),
                                    sample_days: 30,
                                    rank: Some(if retail_mode == 2 { 10 } else { 150 }),
                                    rank_24h_ago: Some(150),
                                    mentions_24h: Some(if retail_mode == 2 { 50 } else { 1 }),
                                    mentions_24h_ago: Some(10),
                                    upvotes_24h: Some(10),
                                    percentile_90d: Some(match retail_mode {
                                        0 => 20.0,
                                        1 => 55.0,
                                        _ => 92.0,
                                    }),
                                    mentions_log_mad_z: None,
                                    percentile_band: None,
                                    mentions_24h_ratio: None,
                                };
                                let wiki = WikiStats {
                                    status: MetricStatus::Ok,
                                    reason: None,
                                    as_of: Some("2026-12-01".into()),
                                    slug: Some("Test".into()),
                                    slug_verified: true,
                                    spike_context: None,
                                    avg_7d_views_per_day: Some(100.0),
                                    median_90d_views_per_day: Some(100.0),
                                    ratio_7d_to_90d_median: Some(if retail_mode == 2 {
                                        2.0
                                    } else {
                                        0.8
                                    }),
                                    percentile_90d: Some(if retail_mode == 0 {
                                        25.0
                                    } else {
                                        95.0
                                    }),
                                    log_z_score: None,
                                    log_mad_z: None,
                                    sample_days: 60,
                                    percentile_band: None,
                                    is_possible_redirect: false,
                                };
                                let forensics_val = base_forensics(forensics_mode == 2);
                                let forensics_opt = (forensics_mode != 0).then_some(&forensics_val);
                                let eps = EpsRevisionStats {
                                    status: MetricStatus::Ok,
                                    reason: None,
                                    as_of: Some("2026-12-01".into()),
                                    target_period: Some("2026-12-31".into()),
                                    eps_current_usd: Some(5.0),
                                    rev_30d_pct: Some(match eps_mode {
                                        1 => -5.0,
                                        2 => 4.0,
                                        _ => 0.0,
                                    }),
                                    rev_90d_pct: Some(if eps_mode == 1 { -8.0 } else { 0.0 }),
                                    confidence_flag: Some("high".into()),
                                    snapshot_days: 30,
                                };
                                let insiders = InsiderStats {
                                    status: MetricStatus::Ok,
                                    reason: None,
                                    as_of: Some("2026-12-01".into()),
                                    net_30d_usd: None,
                                    net_30d_window_end: None,
                                    latest_accession_no: None,
                                    latest_edgar_url: None,
                                    window_days: 90,
                                    confidence_flag: Some("issuer_cik_verified".into()),
                                    skipped_non_issuer_filings: None,
                                    truncated_by_fetch_cap: None,
                                    discretionary_buys: InsiderBucket {
                                        tx_count: if insider_mode == 1 { 2 } else { 0 },
                                        distinct_insiders: if insider_mode == 1 { 2 } else { 0 },
                                        total_usd: if insider_mode == 1 { 100_000.0 } else { 0.0 },
                                        cluster_count_14d: 0,
                                    },
                                    plan_10b5_1_buys: None,
                                    plan_10b5_1_sells: InsiderBucket {
                                        tx_count: if insider_mode == 3 { 4 } else { 0 },
                                        distinct_insiders: 1,
                                        total_usd: if insider_mode == 3 { 500_000.0 } else { 0.0 },
                                        cluster_count_14d: 0,
                                    },
                                    other_sells: InsiderBucket {
                                        tx_count: if insider_mode == 2 { 3 } else { 0 },
                                        distinct_insiders: if insider_mode == 2 { 2 } else { 0 },
                                        total_usd: if insider_mode == 2 { 100_000.0 } else { 0.0 },
                                        cluster_count_14d: 0,
                                    },
                                    exercise_award_noise_90d_usd: None,
                                    tax_withholding_noise_90d_usd: None,
                                    exercise_financed_sells_90d_usd: None,
                                    ten_pct_owner_summary: None,
                                    notable_rows: None,
                                    other_sells_tone: None,
                                    signal_regime: InsiderRegime::Quiet,
                                    discretionary_cluster_buy_30d: (insider_mode == 1).then_some(
                                        DiscretionaryClusterBuy30d {
                                            distinct_insiders: 2,
                                            c_suite_insiders: 1,
                                            officer_insiders: 1,
                                            tx_count: 2,
                                            total_usd: 100_000.0,
                                            role_weighted_usd: 250_000.0,
                                            median_stake_increase_pct: Some(10.0),
                                            window_start: Some("2026-11-10".into()),
                                            window_end: Some("2026-12-01".into()),
                                        },
                                    ),
                                    discretionary_buy_role_weighted_usd: None,
                                    discretionary_net_30d_usd: None,
                                    latest_discretionary_sell_date: None,
                                };
                                let mut acute = Vec::new();
                                match acute_mode {
                                    1 => acute.push(SecAcuteEventRecord {
                                        symbol: "TEST".into(),
                                        accession_no: "0001".into(),
                                        event_kind:
                                            SecAcuteEventKind::Item402NonRelianceRestatement,
                                        form: "8-K".into(),
                                        item_code: Some("4.02".into()),
                                        filing_date: "2026-11-20".into(),
                                        acceptance_datetime: None,
                                        updated_at: 0,
                                        ..Default::default()
                                    }),
                                    2 => acute.push(SecAcuteEventRecord {
                                        symbol: "TEST".into(),
                                        accession_no: "0002".into(),
                                        event_kind:
                                            SecAcuteEventKind::Item203DirectFinancialObligation,
                                        form: "8-K".into(),
                                        item_code: Some("2.03".into()),
                                        filing_date: "2026-11-20".into(),
                                        acceptance_datetime: None,
                                        details: crowd_vs_cash::db::repo::AcuteEventDetails {
                                            obligation_principal_usd: Some(150_000_000.0),
                                            ..Default::default()
                                        },
                                        updated_at: 0,
                                        ..Default::default()
                                    }),
                                    3 => {
                                        for idx in 0..2 {
                                            acute.push(SecAcuteEventRecord {
                                                symbol: "TEST".into(),
                                                accession_no: format!("000{idx}"),
                                                event_kind: SecAcuteEventKind::Form144PlannedSale,
                                                form: "144".into(),
                                                item_code: None,
                                                filing_date: "2026-11-20".into(),
                                                acceptance_datetime: None,
                                                updated_at: 0,
                                                ..Default::default()
                                            });
                                        }
                                    }
                                    _ => {}
                                }
                                let cap = CapitalStats {
                                    issuer_class: IssuerClass::GeneralCorporate,
                                    waterfall_ttm: MetricValue::unavailable(&["ocf"]),
                                    waterfall_period_basis: None,
                                    buyback_efficiency:
                                        MetricValue::<BuybackEfficiency>::unavailable(&["buybacks"]),
                                    shareholder_yield:
                                        MetricValue::<NetShareholderYield>::unavailable(&["div"]),
                                    refinancing: MetricValue::<RefinancingStress>::computed(
                                        RefinancingStress {
                                            debt_ebitda: Some(0.1),
                                            interest_coverage: Some(100.0),
                                            hy_oas_pct: None,
                                            ig_oas_pct: None,
                                            tier: RefinancingTier::Comfortable,
                                        },
                                        None,
                                    ),
                                };

                                let inputs = EmpiricalFlagInputs {
                                    wiki: Some(&wiki),
                                    insiders: Some(&insiders),
                                    retail_chatter: Some(&chatter),
                                    valuation: Some(&val),
                                    eps_revisions: Some(&eps),
                                    forensics: forensics_opt,
                                    capital: Some(&cap),
                                    acute_events: Some(&acute),
                                    quote: Some(&quote),
                                    as_of: Some("2026-12-01"),
                                    ..EmpiricalFlagInputs::default()
                                };
                                let assessment = classify_contrarian_regime(&inputs);
                                let flags = evaluate_empirical_flags(&inputs);
                                let has_neglect = flags.contains(&"contrarian_neglect".to_string());
                                let has_trap = flags.contains(&"crowded_value_trap".to_string());
                                assert!(
                                    !(has_neglect && has_trap),
                                    "contrarian_neglect and crowded_value_trap can NEVER co-occur"
                                );
                                assert_eq!(
                                    has_neglect,
                                    assessment.regime == Some(ContrarianRegime::ContrarianNeglect)
                                );
                                assert_eq!(
                                    has_trap,
                                    assessment.regime == Some(ContrarianRegime::CrowdedValueTrap)
                                );

                                // Check key invariants directly on deterministic grid points
                                if compressed
                                    && !drawdown
                                    && retail_mode == 0
                                    && forensics_mode == 1
                                    && eps_mode != 1
                                    && insider_mode != 2
                                    && acute_mode == 0
                                {
                                    assert_eq!(
                                        assessment.regime,
                                        Some(ContrarianRegime::ContrarianNeglect)
                                    );
                                    if insider_mode == 1 {
                                        assert_eq!(
                                            assessment.conviction_tier,
                                            Some(ContrarianConvictionTier::Elevated)
                                        );
                                    } else {
                                        assert_eq!(
                                            assessment.conviction_tier,
                                            Some(ContrarianConvictionTier::Standard)
                                        );
                                    }
                                }
                                if compressed
                                    && retail_mode == 0
                                    && forensics_mode == 1
                                    && (eps_mode == 1 || insider_mode == 2 || acute_mode == 2)
                                {
                                    assert_ne!(
                                        assessment.regime,
                                        Some(ContrarianRegime::ContrarianNeglect),
                                        "Disconfirmation leg (falling EPS, discretionary selling, or 2.03 debt) must block ContrarianNeglect"
                                    );
                                }
                                if compressed
                                    && retail_mode == 2
                                    && forensics_mode == 1
                                    && eps_mode == 0
                                    && insider_mode == 3
                                    && acute_mode == 0
                                {
                                    assert_ne!(
                                        assessment.regime,
                                        Some(ContrarianRegime::CrowdedValueTrap),
                                        "Planned 10b5-1 selling alone must not trigger CrowdedValueTrap"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Verify stale 80d discretionary buy (outside 30d window) stays Standard vs 10d buy Elevated
    let compressed_val = base_val(true, Some(100.0));
    let clean_for = base_forensics(false);
    let muted_chat = RetailChatterStats {
        status: MetricStatus::Ok,
        reason: None,
        as_of: Some("2026-12-01".into()),
        source: Some("apewisdom".into()),
        sample_days: 30,
        rank: Some(150),
        rank_24h_ago: Some(150),
        mentions_24h: Some(1),
        mentions_24h_ago: Some(10),
        upvotes_24h: Some(10),
        percentile_90d: Some(15.0),
        mentions_log_mad_z: None,
        percentile_band: None,
        mentions_24h_ratio: None,
    };
    let make_insider = |window_end: &str| InsiderStats {
        status: MetricStatus::Ok,
        reason: None,
        as_of: Some(window_end.into()),
        net_30d_usd: None,
        net_30d_window_end: None,
        latest_accession_no: None,
        latest_edgar_url: None,
        window_days: 90,
        confidence_flag: Some("issuer_cik_verified".into()),
        skipped_non_issuer_filings: None,
        truncated_by_fetch_cap: None,
        discretionary_buys: InsiderBucket {
            tx_count: 1,
            distinct_insiders: 1,
            total_usd: 100_000.0,
            cluster_count_14d: 0,
        },
        plan_10b5_1_buys: None,
        plan_10b5_1_sells: InsiderBucket::default(),
        other_sells: InsiderBucket::default(),
        exercise_award_noise_90d_usd: None,
        tax_withholding_noise_90d_usd: None,
        exercise_financed_sells_90d_usd: None,
        ten_pct_owner_summary: None,
        notable_rows: None,
        other_sells_tone: None,
        signal_regime: InsiderRegime::NetBuying,
        discretionary_cluster_buy_30d: Some(DiscretionaryClusterBuy30d {
            distinct_insiders: 2,
            c_suite_insiders: 1,
            officer_insiders: 1,
            tx_count: 2,
            total_usd: 100_000.0,
            role_weighted_usd: 300_000.0,
            median_stake_increase_pct: Some(10.0),
            window_start: Some("2026-08-20".into()),
            window_end: Some(window_end.into()),
        }),
        discretionary_buy_role_weighted_usd: Some(300_000.0),
        discretionary_net_30d_usd: Some(100_000.0),
        latest_discretionary_sell_date: None,
    };
    let stale_ins = make_insider("2026-09-10");
    let stale_res = classify_contrarian_regime(&EmpiricalFlagInputs {
        retail_chatter: Some(&muted_chat),
        valuation: Some(&compressed_val),
        forensics: Some(&clean_for),
        insiders: Some(&stale_ins),
        as_of: Some("2026-12-01"),
        ..EmpiricalFlagInputs::default()
    });
    assert_eq!(
        stale_res.conviction_tier,
        Some(ContrarianConvictionTier::Standard),
        "80-day-old discretionary buy must not elevate ContrarianNeglect tier"
    );

    let fresh_ins = make_insider("2026-11-20");
    let fresh_res = classify_contrarian_regime(&EmpiricalFlagInputs {
        retail_chatter: Some(&muted_chat),
        valuation: Some(&compressed_val),
        forensics: Some(&clean_for),
        insiders: Some(&fresh_ins),
        as_of: Some("2026-12-01"),
        ..EmpiricalFlagInputs::default()
    });
    assert_eq!(
        fresh_res.conviction_tier,
        Some(ContrarianConvictionTier::Elevated)
    );
}

#[test]
fn compute_insider_stats_ignores_non_finite_usd_values_without_panicking() {
    let mut nan_buy = InsiderTxRecord {
        accession_no: "acc-nan".into(),
        line_idx: 0,
        symbol: "TEST".into(),
        filing_date: "2026-12-01".into(),
        trade_date: "2026-12-01".into(),
        insider_name: "ALICE".into(),
        insider_title: "CEO".into(),
        tx_code: "P".into(),
        shares: 100.0,
        price: 10.0,
        usd_value: f64::NAN,
        is_10b5_1: false,
        is_corporate_insider: true,
        is_ten_pct_owner: false,
        ownership_type: "D".into(),
        ..Default::default()
    };
    let inf_sell = InsiderTxRecord {
        accession_no: "acc-inf".into(),
        tx_code: "S".into(),
        insider_name: "BOB".into(),
        usd_value: f64::INFINITY,
        ..nan_buy.clone()
    };
    let mut ten_pct_nan = nan_buy.clone();
    ten_pct_nan.accession_no = "acc-10pct".into();
    ten_pct_nan.is_corporate_insider = false;
    ten_pct_nan.is_ten_pct_owner = true;

    nan_buy.usd_value = f64::NAN;
    let valid_buy = InsiderTxRecord {
        accession_no: "acc-ok".into(),
        insider_name: "CAROL".into(),
        usd_value: 25_000.0,
        ..nan_buy.clone()
    };
    let bob_exercise = InsiderTxRecord {
        accession_no: "acc-bob-ex".into(),
        tx_code: "M".into(),
        insider_name: "BOB".into(),
        usd_value: 0.0,
        ..nan_buy.clone()
    };
    let dave_exercise = InsiderTxRecord {
        accession_no: "acc-dave-ex".into(),
        tx_code: "M".into(),
        insider_name: "DAVE".into(),
        usd_value: 0.0,
        ..nan_buy.clone()
    };
    let dave_valid_sell = InsiderTxRecord {
        accession_no: "acc-dave-ok".into(),
        tx_code: "S".into(),
        insider_name: "DAVE".into(),
        usd_value: 50_000.0,
        ..nan_buy.clone()
    };
    let dave_nan_sell = InsiderTxRecord {
        accession_no: "acc-dave-nan".into(),
        tx_code: "S".into(),
        insider_name: "DAVE".into(),
        usd_value: f64::NAN,
        ..nan_buy.clone()
    };

    let stats = compute_insider_stats(
        &[
            nan_buy,
            inf_sell,
            ten_pct_nan,
            valid_buy,
            bob_exercise,
            dave_exercise,
            dave_valid_sell,
            dave_nan_sell,
        ],
        true,
        30,
    );
    assert_eq!(stats.discretionary_buys.total_usd, 25_000.0);
    assert!(stats.discretionary_net_30d_usd.is_some_and(f64::is_finite));
    assert!(
        stats
            .ten_pct_owner_summary
            .is_some_and(|s| s.buys_usd.is_finite())
    );
    assert_eq!(stats.exercise_financed_sells_90d_usd, Some(50_000.0));
}

#[test]
fn valuation_normalizes_negative_outflow_buybacks_usd() {
    let mut rows = Vec::new();
    for (pe, fp) in [
        ("2025-03-31", "Q1"),
        ("2025-06-30", "Q2"),
        ("2025-09-30", "Q3"),
        ("2025-12-31", "Q4"),
    ] {
        rows.push(SecXbrlQuarterRecord {
            symbol: "OUT".into(),
            period_end: pe.into(),
            fiscal_period: fp.into(),
            form: "10-Q".into(),
            revenue_usd: Some(250.0),
            operating_income_usd: Some(50.0),
            net_income_usd: Some(40.0),
            ocf_usd: Some(60.0),
            capex_usd: Some(-10.0),
            buybacks_usd: Some(-25.0),
            ..Default::default()
        });
    }
    let val_cache = CompanyValuationRecord {
        symbol: "OUT".into(),
        source: "finnhub".into(),
        currency: Some("USD".into()),
        finnhub_industry: None,
        market_cap_usd: Some(1_000.0),
        shares_outstanding: Some(100.0),
        pe_ttm: None,
        forward_pe: None,
        pb_annual: None,
        equity_p_fcf_ttm: None,
        ev_to_ebitda_ttm: None,
        operating_margin_ttm_pct: None,
        week_52_high: None,
        week_52_low: None,
        series_json: None,
        updated_at: 1_796_300_000,
    };
    let stats = crowd_vs_cash::stats::compute_valuation_stats_for_issuer(
        None,
        Some(&val_cache),
        &rows,
        crowd_vs_cash::stats::IssuerClass::GeneralCorporate,
    );
    assert_eq!(stats.gross_buyback_yield_pct, Some(10.0));
}

#[test]
fn legacy_cached_json_round_trips_backward_compat_and_corrupt_series_note() {
    use crowd_vs_cash::db::repo::FilingTextDiffRecord;
    use crowd_vs_cash::service::FilingTextDiffSummary;
    use crowd_vs_cash::sources::finnhub::FinnhubMetricSeries;
    use crowd_vs_cash::sources::kalshi::KalshiSeriesEntry;

    // 1. Legacy SnapshotMetrics missing `prediction_probabilities` (pre-v2 rows).
    let legacy_snap_metrics: SnapshotMetrics =
        serde_json::from_str("{}").expect("SnapshotMetrics {{}}");
    assert!(legacy_snap_metrics.prediction_probabilities.is_empty());

    // 2. FinnhubMetricSeries partial / empty JSON + corrupt series_json surfaces note in reason.
    let empty_series: FinnhubMetricSeries =
        serde_json::from_str("{}").expect("empty FinnhubMetricSeries");
    assert!(empty_series.pe.is_empty());
    let partial_series: FinnhubMetricSeries =
        serde_json::from_str(r#"{"pe":[["2025-01-01",15.0]]}"#)
            .expect("partial FinnhubMetricSeries");
    assert_eq!(partial_series.pe.len(), 1);

    let corrupt_val = CompanyValuationRecord {
        symbol: "CORR".into(),
        source: "finnhub".into(),
        currency: Some("USD".into()),
        finnhub_industry: None,
        market_cap_usd: Some(1_000.0),
        shares_outstanding: Some(100.0),
        pe_ttm: Some(15.0),
        forward_pe: None,
        pb_annual: None,
        equity_p_fcf_ttm: None,
        ev_to_ebitda_ttm: None,
        operating_margin_ttm_pct: None,
        week_52_high: None,
        week_52_low: None,
        series_json: Some("{corrupt-json".into()),
        updated_at: 1_796_300_000,
    };
    let val_stats = crowd_vs_cash::stats::compute_valuation_stats_for_issuer(
        None,
        Some(&corrupt_val),
        &[],
        crowd_vs_cash::stats::IssuerClass::GeneralCorporate,
    );
    assert!(
        val_stats
            .reason
            .as_deref()
            .is_some_and(|r| r.contains("series_json malformed")),
        "corrupt series_json must surface in ValuationStats.reason: {:?}",
        val_stats.reason
    );

    // 3. Legacy FilingTextDiffRecord provenance_json without extractor_version or redline_truncated.
    let legacy_diff = FilingTextDiffRecord {
        symbol: "TEST".into(),
        form: "10-K".into(),
        period_key: "FY2025".into(),
        item_code: "risk_factors".into(),
        accession_no: "0001-25-000001".into(),
        prev_accession: None,
        filing_date: "2025-02-01".into(),
        added_paragraphs: 1,
        removed_paragraphs: 0,
        jaccard_churn: Some(0.1),
        risk_keywords: None,
        excerpt: Some("Legacy risk excerpt.".into()),
        extraction_confidence: "full".into(),
        provenance_json: r#"{"redline_tokens":[{"kind":"added","text":"Legacy token"}]}"#.into(),
        modal_hardening_count: 0,
        priority_score: 1.0,
        thesis_drift_excerpt: None,
        updated_at: 0,
    };
    let summary = FilingTextDiffSummary::from(legacy_diff);
    assert_eq!(summary.redline_tokens.len(), 1);
    assert!(!summary.redline_truncated);

    // 4. Minimal KalshiSeriesEntry JSON.
    let kalshi_entry: KalshiSeriesEntry =
        serde_json::from_str(r#"{"ticker":"KXFED","title":"Fed"}"#).expect("KalshiSeriesEntry");
    assert_eq!(kalshi_entry.ticker, "KXFED");
}

#[test]
fn test_wiki_stats_unified_7d_window() {
    use crowd_vs_cash::stats::log_mad_z;

    let start = NaiveDate::from_ymd_opt(2026, 9, 10).expect("valid start date");
    let mut rows = Vec::new();
    for i in 0..90_i64 {
        let day = start + Duration::days(i);
        let views = if i < 55 {
            4_800 + (i % 5) * 100
        } else if i < 82 {
            34_000 + (i % 4) * 1_500
        } else {
            16_747
        };
        rows.push(DailyMetricRow {
            symbol: "NVDA".into(),
            trade_date: day.format("%Y-%m-%d").to_string(),
            wiki_views: Some(views),
            finra_short_vol: None,
            finra_total_vol: None,
            finra_short_ratio: None,
            updated_at: 0,
        });
    }

    let stats = compute_wiki_stats(&rows, Some("Nvidia".into()), "NVDA", "NVIDIA Corp");
    assert_eq!(
        stats.status,
        MetricStatus::Ok,
        "90d contiguous series must produce Ok WikiStats"
    );

    let series: Vec<(&str, f64)> = rows
        .iter()
        .map(|r| (r.trade_date.as_str(), r.wiki_views.unwrap_or(0) as f64))
        .collect();
    let r7 = rolling_dated_means(&series, 7, 1);
    let latest_7d = *r7.last().expect("rolling_7d non-empty");
    let expected_median = median(&r7).expect("rolling_7d median");
    assert_eq!(
        stats.median_90d_views_per_day,
        Some(round2(expected_median)),
        "median_90d_views_per_day must come from rolling_7d, not raw 1d views"
    );
    assert_eq!(
        stats.ratio_7d_to_90d_median,
        Some(round2(latest_7d / expected_median)),
        "ratio_7d_to_90d_median must divide latest_7d by rolling_7d median"
    );
    assert_eq!(
        stats.percentile_90d,
        Some(round2(
            empirical_percentile(&r7, latest_7d).expect("percentile")
        )),
        "percentile_90d must rank latest_7d against rolling_7d"
    );
    assert_eq!(
        stats.log_mad_z,
        log_mad_z(&r7, latest_7d).map(round2),
        "log_mad_z must score latest_7d against rolling_7d"
    );
}

#[test]
fn modified_paragraph_governance_edit_does_not_trigger_forensic_distress_gate() {
    let prev = FilingText {
        accession_no: "0001-25-000100".into(),
        filing_date: "2025-11-03".into(),
        report_date: Some("2025-09-30".into()),
        lines: vec![
            "ITEM 1A. RISK FACTORS".to_string(),
            "Under our share repurchase program, shares may be repurchased when the Chairman of the Board believes the repurchase price is below Berkshire's intrinsic value, conservatively determined, provided consolidated liquidity remains ample and there is no insolvency or default under subsidiary credit agreements.".to_string(),
        ],
    };
    let curr_governance_edit = FilingText {
        accession_no: "0001-26-000100".into(),
        filing_date: "2026-11-02".into(),
        report_date: Some("2026-09-30".into()),
        lines: vec![
            "ITEM 1A. RISK FACTORS".to_string(),
            "Under our share repurchase program, shares may be repurchased when the CEO, in consultation with the Chairman of the Board, believes the repurchase price is below Berkshire's intrinsic value, conservatively determined, provided consolidated liquidity remains ample and there is no insolvency or default under subsidiary credit agreements.".to_string(),
        ],
    };

    let diffs_benign = compute_filing_text_diffs(
        "BRK-B",
        "10-Q",
        QUARTERLY_REPORT_SECTIONS,
        &curr_governance_edit,
        Some(&prev),
    );
    assert_eq!(diffs_benign.len(), 1);
    assert_eq!(diffs_benign[0].added_paragraphs, 1);
    assert_eq!(diffs_benign[0].removed_paragraphs, 1);
    assert_eq!(diffs_benign[0].risk_keywords, None);

    let gate_inputs_benign: Vec<FilingDiffGateInput<'_>> = diffs_benign
        .iter()
        .map(|d| FilingDiffGateInput {
            form: &d.form,
            item_code: &d.item_code,
            is_material: true,
            jaccard_churn: d.jaccard_churn,
            risk_keywords: d.risk_keywords.as_deref(),
        })
        .collect();
    let gate_benign = evaluate_forensic_gate(
        &EmpiricalFlagInputs {
            filing_diffs: Some(&gate_inputs_benign),
            ..EmpiricalFlagInputs::default()
        },
        &RegimeThresholds::DEFAULT,
    );
    assert!(
        !gate_benign.active
            && !gate_benign
                .triggers
                .contains(&ForensicTrigger::SevereFilingDistressKeywords),
        "routine governance edit must not activate forensic distress gate: {gate_benign:?}"
    );

    // True-positive control: new genuine distress language in the same modified paragraph.
    let curr_true_positive = FilingText {
        accession_no: "0001-26-000101".into(),
        filing_date: "2026-11-02".into(),
        report_date: Some("2026-09-30".into()),
        lines: vec![
            "ITEM 1A. RISK FACTORS".to_string(),
            "Under our share repurchase program, shares may be repurchased when the CEO, in consultation with the Chairman of the Board, believes the repurchase price is below Berkshire's intrinsic value, conservatively determined, provided consolidated liquidity remains ample and there is no insolvency or default under subsidiary credit agreements. Following recent operating losses, a credit facility default and liquidity shortfall have created substantial doubt regarding going concern.".to_string(),
        ],
    };
    let diffs_tp = compute_filing_text_diffs(
        "BRK-B",
        "10-Q",
        QUARTERLY_REPORT_SECTIONS,
        &curr_true_positive,
        Some(&prev),
    );
    let gate_inputs_tp: Vec<FilingDiffGateInput<'_>> = diffs_tp
        .iter()
        .map(|d| FilingDiffGateInput {
            form: &d.form,
            item_code: &d.item_code,
            is_material: true,
            jaccard_churn: d.jaccard_churn,
            risk_keywords: d.risk_keywords.as_deref(),
        })
        .collect();
    let gate_tp = evaluate_forensic_gate(
        &EmpiricalFlagInputs {
            filing_diffs: Some(&gate_inputs_tp),
            ..EmpiricalFlagInputs::default()
        },
        &RegimeThresholds::DEFAULT,
    );
    assert!(
        gate_tp.active
            && gate_tp
                .triggers
                .contains(&ForensicTrigger::SevereFilingDistressKeywords),
        "newly added genuine distress terms must activate forensic distress gate: {gate_tp:?}"
    );
}
