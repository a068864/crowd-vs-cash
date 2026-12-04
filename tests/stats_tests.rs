use crowd_vs_cash::db::repo::{DailyMetricRow, InsiderTxRecord, TickerRecord};
use crowd_vs_cash::db::Db;
use crowd_vs_cash::stats::{
    compute_empirical_flags, compute_finra_short_stats, compute_gdelt_stats, compute_insider_stats,
    compute_wiki_stats, empirical_percentile, median, LinkedMarketStats,
};

fn synthetic_daily_rows(days: usize) -> Vec<DailyMetricRow> {
    (0..days)
        .map(|i| {
            let is_tail = i >= days.saturating_sub(7);
            DailyMetricRow {
                symbol: "NVDA".to_string(),
                trade_date: format!("2026-09-{:02}", (i % 28) + 1),
                wiki_views: Some(if is_tail { 90_000 } else { 20_000 + (i as i64 * 100) }),
                gdelt_vol_share: Some(if is_tail { 0.85 } else { 0.15 + (i as f64 * 0.002) }),
                gdelt_tone: Some(if is_tail { -4.5 } else { 1.0 + (i as f64 * 0.01) }),
                finra_short_vol: Some(500_000.0),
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

#[test]
fn empirical_percentiles_and_flags_work_without_composite_weights() {
    assert_eq!(median(&[10.0, 2.0, 30.0]), Some(10.0));
    assert_eq!(median(&[10.0, 20.0, 30.0, 40.0]), Some(25.0));

    let pct = empirical_percentile(&[1.0, 2.0, 3.0, 4.0, 5.0], 5.0).unwrap();
    assert!((pct - 90.0).abs() < 1e-6);

    let rows = synthetic_daily_rows(60);
    let wiki = compute_wiki_stats(&rows, Some("Nvidia".into())).unwrap();
    assert!(wiki.percentile_90d >= 90.0);
    assert!(wiki.ratio_7d_to_90d_median.unwrap() > 3.0);

    let gdelt = compute_gdelt_stats(&rows).unwrap();
    assert!(gdelt.vol_percentile_90d.unwrap() >= 90.0);
    assert!(gdelt.tone_percentile_90d.unwrap() <= 10.0);

    let finra = compute_finra_short_stats(&rows).unwrap();
    assert!(finra.percentile_90d >= 90.0);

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
        },
    ];
    let insiders = compute_insider_stats(&txs);
    assert_eq!(insiders.distinct_buyers, 2);
    assert_eq!(insiders.buys_usd, 300_000.0);

    let markets = vec![LinkedMarketStats {
        venue: "kalshi".into(),
        external_id: "KXTEST".into(),
        title: "Test Contract".into(),
        relation: "bullish".into(),
        yes_prob: Some(0.65),
        delta_24h: Some(0.03),
        delta_7d: Some(0.14),
        delta_14d: Some(0.18),
        volume_usd: Some(50_000.0),
        spread: Some(0.02),
    }];

    let flags = compute_empirical_flags(
        Some(&wiki),
        Some(&gdelt),
        Some(&finra),
        Some(&insiders),
        &markets,
    );
    assert!(flags.contains(&"wiki_attention_spike".to_string()));
    assert!(flags.contains(&"gdelt_coverage_spike".to_string()));
    assert!(flags.contains(&"gdelt_tone_bottom_decile".to_string()));
    assert!(flags.contains(&"finra_short_top_decile".to_string()));
    assert!(flags.contains(&"insider_cluster_buying".to_string()));
    assert!(flags.contains(&"odds_sharp_move".to_string()));
}

#[test]
fn min_sample_guard_prevents_spurious_flags() {
    let small_rows = synthetic_daily_rows(10);
    let wiki = compute_wiki_stats(&small_rows, None).unwrap();
    let gdelt = compute_gdelt_stats(&small_rows).unwrap();
    let finra = compute_finra_short_stats(&small_rows).unwrap();
    let flags = compute_empirical_flags(Some(&wiki), Some(&gdelt), Some(&finra), None, &[]);
    assert!(flags.is_empty(), "flags must not fire on tiny sample sizes");
}

#[tokio::test]
async fn sqlite_migrations_and_roundtrip_work() {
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
}
