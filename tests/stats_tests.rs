use std::collections::BTreeMap;

use crowd_vs_cash::config::AppConfig;
use crowd_vs_cash::db::repo::{DailyMetricRow, InsiderTxRecord, TextEvidenceRecord, TickerRecord};
use crowd_vs_cash::db::Db;
use crowd_vs_cash::service::{
    build_untrusted_text_table, CvcService, TickerDossier, TICKER_DOSSIER_SCHEMA,
};
use crowd_vs_cash::sources::SourceClients;
use crowd_vs_cash::stats::{
    compute_empirical_flags, compute_finra_short_stats, compute_gdelt_stats, compute_insider_stats,
    compute_prediction_markets_stats, compute_scan_changes, compute_wiki_stats,
    empirical_percentile, median, DossierSnapshot, LinkedMarketStats, MetricStatus,
};

fn synthetic_daily_rows(days: usize) -> Vec<DailyMetricRow> {
    (0..days)
        .map(|i| {
            let is_tail = i >= days.saturating_sub(7);
            DailyMetricRow {
                symbol: "NVDA".to_string(),
                trade_date: format!("2026-{:02}-{:02}", 9 + (i / 28), (i % 28) + 1),
                wiki_views: Some(if is_tail {
                    90_000
                } else {
                    20_000 + (i as i64 * 100)
                }),
                gdelt_vol_share: Some(if is_tail {
                    0.85
                } else {
                    0.15 + (i as f64 * 0.002)
                }),
                gdelt_tone: Some(if is_tail {
                    -4.5
                } else {
                    1.0 + (i as f64 * 0.01)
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
                close_price: None,
                analyst_buy_pct: None,
                analyst_count: None,
                updated_at: 1_796_000_000,
            }
        })
        .collect()
}

#[test]
fn empirical_percentiles_and_flags_work_without_composite_weights() {
    assert_eq!(median(&[10.0, 2.0, 30.0]), Some(10.0));
    assert_eq!(median(&[10.0, 20.0, 30.0, 40.0]), Some(25.0));

    let pct = empirical_percentile(&[1.0, 2.0, 3.0, 4.0, 5.0], 5.0).unwrap();
    assert!((pct - 90.0).abs() < 1e-6);

    let rows = synthetic_daily_rows(60);
    let wiki = compute_wiki_stats(&rows, Some("Nvidia".into()), "NVDA", "Nvidia", false);
    assert_eq!(wiki.status, MetricStatus::Ok);
    assert!(wiki.slug_verified);
    assert!(wiki.percentile_90d.unwrap() >= 90.0);
    assert!(wiki.ratio_7d_to_90d_median.unwrap() > 3.0);

    let gdelt = compute_gdelt_stats(&rows);
    assert_eq!(gdelt.status, MetricStatus::Ok);
    assert!(gdelt.vol_percentile_90d.unwrap() >= 90.0);
    assert!(gdelt.tone_percentile_90d.unwrap() <= 10.0);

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
        },
    ];
    let insiders = compute_insider_stats(&txs, false, true, finra.sample_days);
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
        as_of_utc: Some("2026-12-04T08:00:00Z".into()),
    }];
    let pm = compute_prediction_markets_stats(&markets);
    assert_eq!(pm.status, MetricStatus::Ok);
    assert_eq!(pm.max_abs_delta_7d_pp, Some(14.0));

    let flags = compute_empirical_flags(&wiki, &gdelt, &finra, &insiders, &pm);
    assert!(flags.contains(&"wiki_attention_spike".to_string()));
    assert!(flags.contains(&"gdelt_coverage_spike".to_string()));
    assert!(flags.contains(&"gdelt_tone_bottom_decile".to_string()));
    assert!(flags.contains(&"finra_short_top_decile".to_string()));
    assert!(flags.contains(&"insider_cluster_buying".to_string()));
    assert!(flags.contains(&"odds_sharp_move".to_string()));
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
        false,
    );
    assert_eq!(wiki.status, MetricStatus::Suspect);
    assert!(!wiki.slug_verified);
    assert!(wiki.percentile_90d.is_none(), "suspect wiki must null percentile");
    assert!(wiki.reason.is_some());

    // Valid slug with <30 days must be Thin with null percentile
    let valid_thin_rows = synthetic_daily_rows(15);
    let wiki_thin = compute_wiki_stats(
        &valid_thin_rows,
        Some("Nvidia".into()),
        "NVDA",
        "Nvidia",
        false,
    );
    assert_eq!(wiki_thin.status, MetricStatus::Thin);
    assert!(wiki_thin.slug_verified);
    assert!(wiki_thin.percentile_90d.is_none());

    let gdelt = compute_gdelt_stats(&small_rows);
    assert_eq!(gdelt.status, MetricStatus::Thin);
    assert!(gdelt.vol_percentile_90d.is_none());
    assert!(gdelt.tone_percentile_90d.is_none());

    let finra = compute_finra_short_stats(&small_rows);
    assert_eq!(finra.status, MetricStatus::Thin);
    assert!(finra.percentile_90d.is_none(), "thin FINRA must null percentile");

    // Percent-encoded slug (like S%26P_500) must also fail slug_verified
    let spy_wiki = compute_wiki_stats(
        &valid_thin_rows,
        Some("S%26P_500".into()),
        "SPY",
        "SPY",
        true,
    );
    assert_eq!(spy_wiki.status, MetricStatus::Suspect);
    assert!(!spy_wiki.slug_verified);
    assert!(spy_wiki.percentile_90d.is_none());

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
        },
    ];
    let insiders = compute_insider_stats(&ipo_txs, false, true, finra.sample_days);
    assert_eq!(insiders.status, MetricStatus::Suspect);
    assert_eq!(insiders.other_sells.distinct_insiders, 3);
    assert_eq!(insiders.other_sells.cluster_count_14d, 1);

    let pm_none = compute_prediction_markets_stats(&[]);
    assert_eq!(pm_none.status, MetricStatus::Missing);
    assert_eq!(pm_none.linked_count, 0);
    assert!(pm_none.contracts.is_none());

    let flags = compute_empirical_flags(&wiki, &gdelt, &finra, &insiders, &pm_none);
    assert!(flags.is_empty(), "flags must not fire on thin/suspect/missing metrics");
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
        },
    ];
    let ins = compute_insider_stats(&txs, false, true, 60);
    assert_eq!(ins.status, MetricStatus::Ok);
    assert_eq!(ins.plan_10b5_1_sells.tx_count, 3);
    assert_eq!(ins.plan_10b5_1_sells.distinct_insiders, 3);
    assert_eq!(ins.plan_10b5_1_sells.cluster_count_14d, 1);
    assert_eq!(ins.other_sells.tx_count, 0);

    let rows = synthetic_daily_rows(5);
    let wiki = compute_wiki_stats(&rows, None, "NVDA", "Nvidia", false);
    let gdelt = compute_gdelt_stats(&rows);
    let finra = compute_finra_short_stats(&rows);
    let pm = compute_prediction_markets_stats(&[]);
    let flags = compute_empirical_flags(&wiki, &gdelt, &finra, &ins, &pm);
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
            title_or_text: "[Yahoo] Nvidia shares slip after <b>AI report</b> https://spam.example/x".into(),
            url: Some("https://finnhub.io/api/news?id=123".into()),
            raw_tone: None,
        },
        TextEvidenceRecord {
            id: "2".into(),
            symbol: "NVDA".into(),
            source: "google_news".into(),
            published_at: 1_796_362_000,
            title_or_text: "Nvidia shares slip after AI report - Yahoo Finance".into(),
            url: Some("https://news.google.com/rss/articles/LONG_TRACKING".into()),
            raw_tone: None,
        },
        TextEvidenceRecord {
            id: "3".into(),
            symbol: "NVDA".into(),
            source: "yahoo_rss".into(),
            published_at: 1_796_361_000,
            title_or_text: "Distinct semiconductor demand outlook for 2027".into(),
            url: Some("https://finance.yahoo.com/news/2".into()),
            raw_tone: None,
        },
    ];
    let (tbl, deduped, latest, sources) = build_untrusted_text_table(items, "H", 10);
    assert_eq!(tbl.columns, vec!["id", "date", "source", "text"]);
    assert_eq!(tbl.rows.len(), 2);
    assert_eq!(deduped, 1);
    assert_eq!(tbl.rows[0][0], "H1");
    assert_eq!(tbl.rows[1][0], "H2");
    let first_text = tbl.rows[0][3].as_str().unwrap();
    assert!(!first_text.contains("<b>"));
    assert!(!first_text.contains("https://"));
    assert!(latest.is_some());
    assert!(sources.contains("finnhub"));
}

#[test]
fn scan_changes_diffs_flags_metrics_and_market_odds() {
    let mut prev_mkts = BTreeMap::new();
    prev_mkts.insert("kalshi:KX1".into(), 42.0);
    let prev = DossierSnapshot {
        scanned_at_utc: "2026-12-03T08:00:00Z".into(),
        empirical_flags: vec!["wiki_attention_spike".into()],
        quote_price_usd: Some(150.0),
        wiki_percentile_90d: Some(92.0),
        wiki_ratio_7d_to_90d_median: Some(2.5),
        gdelt_vol_percentile_90d: None,
        gdelt_tone_percentile_90d: None,
        finra_short_percentile_90d: Some(35.0),
        finra_short_10d_avg_pct: Some(34.0),
        insider_discretionary_buys_usd: Some(0.0),
        insider_discretionary_buyers: Some(0),
        insider_other_sells_usd: Some(100_000.0),
        insider_plan_10b5_1_sells_usd: Some(50_000.0),
        analyst_buy_pct: Some(80.0),
        cftc_cot_percentile_52w: None,
        news_velocity_pctl_90d: None,
        pe_ttm: None,
        fcf_yield_pct: None,
        retail_chatter_rank: None,
        linked_market_yes_prob_pct: prev_mkts,
    };

    let mut curr_mkts = BTreeMap::new();
    curr_mkts.insert("kalshi:KX1".into(), 55.5);
    let curr = DossierSnapshot {
        scanned_at_utc: "2026-12-04T08:00:00Z".into(),
        empirical_flags: vec!["odds_sharp_move".into()],
        quote_price_usd: Some(154.25),
        wiki_percentile_90d: Some(80.0),
        wiki_ratio_7d_to_90d_median: Some(2.5),
        gdelt_vol_percentile_90d: None,
        gdelt_tone_percentile_90d: None,
        finra_short_percentile_90d: Some(35.0),
        finra_short_10d_avg_pct: Some(34.0),
        insider_discretionary_buys_usd: Some(250_000.0),
        insider_discretionary_buyers: Some(1),
        insider_other_sells_usd: Some(100_000.0),
        insider_plan_10b5_1_sells_usd: Some(50_000.0),
        analyst_buy_pct: Some(80.0),
        cftc_cot_percentile_52w: None,
        news_velocity_pctl_90d: None,
        pe_ttm: None,
        fcf_yield_pct: None,
        retail_chatter_rank: None,
        linked_market_yes_prob_pct: curr_mkts,
    };

    let diff = compute_scan_changes(&prev, &curr);
    assert!(!diff.unchanged);
    assert_eq!(diff.flags_added, vec!["odds_sharp_move"]);
    assert_eq!(diff.flags_removed, vec!["wiki_attention_spike"]);
    assert_eq!(diff.metric_deltas.get("quote_price_usd"), Some(&4.25));
    assert_eq!(diff.metric_deltas.get("wiki_percentile_90d"), Some(&-12.0));
    assert_eq!(diff.metric_deltas.get("insider_discretionary_buys_usd"), Some(&250_000.0));
    assert_eq!(diff.market_odds_deltas_pp.get("kalshi:KX1"), Some(&13.5));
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
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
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
async fn sqlite_migrations_snapshot_diff_and_untrusted_text_last_work() {
    let db = Db::open_in_memory().await.unwrap();
    let rec = TickerRecord {
        symbol: "NVDA".into(),
        name: "Nvidia".into(),
        cik: Some("0001045810".into()),
        wiki_slug: Some("Nvidia".into()),
        trends_query: None,
        gdelt_query: Some("(\"Nvidia\" OR \"NVDA\")".into()),
        is_macro_etf: false,
        added_at: 1_796_000_000,
    };
    db.upsert_ticker(&rec).await.unwrap();
    let fetched = db.get_ticker("NVDA").await.unwrap().unwrap();
    assert_eq!(fetched.cik.as_deref(), Some("0001045810"));

    db.cache_put("k1", "{\"ok\":true}", 3600).await.unwrap();
    let hit = db.cache_get("k1", false).await.unwrap().unwrap();
    assert_eq!(hit.body_text, "{\"ok\":true}");

    // End-to-end dossier build: first scan has null diff, second scan diffs against SQLite snapshot,
    // no linked markets -> status=missing, and `untrusted_text` is the LAST JSON key.
    let cfg = AppConfig::load();
    let clients = SourceClients::new(&cfg).unwrap();
    let svc = CvcService::from_parts(cfg, db, clients);

    let d1 = svc.build_ticker_dossier(&rec, false, vec![]).await.unwrap();
    assert_eq!(d1.schema, TICKER_DOSSIER_SCHEMA);
    assert!(d1.changes_since_last_scan.is_none());
    assert_eq!(d1.prediction_markets.status, MetricStatus::Missing);
    assert!(d1.prediction_markets.contracts.is_none());

    let raw_json = serde_json::to_string(&d1).unwrap();
    let untrusted_pos = raw_json.rfind("\"untrusted_text\":").unwrap();
    let source_err_pos = raw_json.rfind("\"source_errors\":").unwrap();
    assert!(
        untrusted_pos > source_err_pos,
        "untrusted_text must be serialized last in TickerDossier"
    );

    let d2 = svc.build_ticker_dossier(&rec, false, vec![]).await.unwrap();
    let diff = d2.changes_since_last_scan.expect("second scan must emit diff");
    assert!(diff.unchanged);
}
