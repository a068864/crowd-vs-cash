use crowd_vs_cash::db::Db;
use crowd_vs_cash::db::repo::{
    InsiderSyncMetaRecord, TextEvidenceRecord, TickerRecord, WikiSpikeAuditRecord,
};

#[tokio::test]
async fn fresh_database_matches_squashed_initial_schema() {
    let db = Db::open_in_memory().await.unwrap();

    let tables: Vec<(String, String)> = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT name, sql FROM sqlite_master
                 WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
                 ORDER BY name",
            )?;
            stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect()
        })
        .await
        .unwrap();

    let table_names: Vec<_> = tables.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        table_names,
        vec![
            "analyst_recommendations",
            "api_quota_ledger",
            "cftc_cot_reports",
            "company_valuation_cache",
            "daily_metrics",
            "dossier_snapshots",
            "earnings_records",
            "eps_estimate_snapshots",
            "insider_sync_meta",
            "insider_transactions",
            "market_quotes",
            "prediction_snapshots",
            "raw_http_cache",
            "retail_chatter_daily",
            "sec_xbrl_quarters",
            "text_evidence",
            "ticker_event_links",
            "tickers",
            "wiki_spike_audits",
        ]
    );
    for (name, sql) in &tables {
        assert!(sql.trim_end().ends_with(") STRICT"), "{name} is not STRICT");
    }

    let indexes: Vec<String> = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT name FROM sqlite_master
                 WHERE type = 'index' AND sql IS NOT NULL
                 ORDER BY name",
            )?;
            stmt.query_map([], |row| row.get::<_, String>(0))?.collect()
        })
        .await
        .unwrap();
    assert_eq!(
        indexes,
        vec![
            "idx_analyst_rec_symbol_period",
            "idx_cftc_contract_date",
            "idx_daily_metrics_symbol_date",
            "idx_dossier_snapshots_symbol_id",
            "idx_earnings_symbol_period",
            "idx_eps_snap_symbol_period",
            "idx_evidence_symbol_time",
            "idx_insider_symbol_date",
            "idx_pred_link_time",
            "idx_retail_chatter_symbol_date",
            "idx_sec_xbrl_symbol_end",
        ]
    );

    let daily_metric_columns: Vec<String> = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare("PRAGMA table_info(daily_metrics)")?;
            stmt.query_map([], |row| row.get::<_, String>(1))?.collect()
        })
        .await
        .unwrap();
    assert_eq!(
        daily_metric_columns,
        vec![
            "symbol",
            "trade_date",
            "wiki_views",
            "finra_short_vol",
            "finra_total_vol",
            "finra_short_ratio",
            "updated_at",
        ]
    );
}

#[tokio::test]
async fn repo_crud_roundtrips_for_tickers_metrics_links_evidence_and_metadata() {
    let db = Db::open_in_memory().await.unwrap();

    // Ticker upsert, update, list, delete
    let aapl = TickerRecord {
        symbol: "AAPL".into(),
        name: "Apple".into(),
        cik: Some("0000320193".into()),
        wiki_slug: Some("Apple_Inc.".into()),
        added_at: 1_700_000_000,
    };
    db.upsert_ticker(&aapl).await.unwrap();
    db.upsert_ticker(&TickerRecord {
        symbol: "NVDA".into(),
        name: "Nvidia".into(),
        cik: Some("0001045810".into()),
        wiki_slug: Some("Nvidia".into()),
        added_at: 1_700_000_100,
    })
    .await
    .unwrap();

    let fetched = db.get_ticker("AAPL").await.unwrap().unwrap();
    assert_eq!(fetched.name, "Apple");
    assert_eq!(db.list_tickers().await.unwrap().len(), 2);
    assert!(db.delete_ticker("NVDA").await.unwrap());
    assert!(!db.delete_ticker("NVDA").await.unwrap());

    // Daily metrics merge (wiki + FINRA on overlapping dates) and since-date filtering
    db.upsert_wiki_views(
        "AAPL",
        &[
            ("2026-11-01".into(), 1000),
            ("2026-11-02".into(), 1200),
            ("2026-11-03".into(), 1500),
        ],
    )
    .await
    .unwrap();
    db.upsert_finra_short_rows(&[("AAPL".into(), "2026-11-02".into(), 500.0, 1000.0, 0.5)])
        .await
        .unwrap();

    let rows = db.get_daily_metrics("AAPL", "2026-11-02").await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].trade_date, "2026-11-02");
    assert_eq!(rows[0].wiki_views, Some(1200));
    assert_eq!(rows[0].finra_short_ratio, Some(0.5));
    assert_eq!(rows[1].trade_date, "2026-11-03");
    assert_eq!(rows[1].finra_short_ratio, None);

    // Event links + prediction snapshots ordering & limit
    let link = db
        .upsert_event_link("AAPL", "kalshi", "KXAAPL", "Apple > $250", "bullish")
        .await
        .unwrap();
    assert_eq!(link.symbol, "AAPL");
    assert_eq!(db.list_event_links("AAPL").await.unwrap().len(), 1);

    db.insert_prediction_snapshot(link.id, 1_700_000_000, 0.45, Some(10_000.0), Some(0.02))
        .await
        .unwrap();
    db.insert_prediction_snapshot(link.id, 1_700_086_400, 0.58, Some(15_000.0), Some(0.01))
        .await
        .unwrap();
    let snaps = db.get_prediction_snapshots(link.id, 10).await.unwrap();
    assert_eq!(snaps.len(), 2);
    assert_eq!(snaps[0].yes_prob, 0.45);
    assert_eq!(snaps[1].yes_prob, 0.58);

    // Text evidence queries (source filter + since timestamp)
    db.upsert_text_evidence(&[
        TextEvidenceRecord {
            id: "ev1".into(),
            symbol: "AAPL".into(),
            source: "finnhub".into(),
            published_at: 1_700_000_000,
            title_or_text: "Older headline".into(),
            url: Some("https://example.com/1".into()),
        },
        TextEvidenceRecord {
            id: "ev2".into(),
            symbol: "AAPL".into(),
            source: "sec_filing".into(),
            published_at: 1_700_100_000,
            title_or_text: "8-K: Item 2.02".into(),
            url: None,
        },
    ])
    .await
    .unwrap();
    let filings = db
        .get_recent_text_evidence("AAPL", &["sec_filing"], 10)
        .await
        .unwrap();
    assert_eq!(filings.len(), 1);
    assert_eq!(filings[0].id, "ev2");
    assert!(
        db.get_text_evidence_since("AAPL", &[], 1_700_050_000, 10)
            .await
            .unwrap()
            .is_empty()
    );
    let recent = db
        .get_text_evidence_since("AAPL", &["finnhub", "sec_filing"], 1_700_050_000, 10)
        .await
        .unwrap();
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].id, "ev2");

    // Insider sync meta + Wiki spike audit roundtrip
    db.upsert_insider_sync_meta(&InsiderSyncMetaRecord {
        symbol: "AAPL".into(),
        skipped_non_issuer_filings: 3,
        truncated_by_fetch_cap: true,
        updated_at: 1_700_000_000,
    })
    .await
    .unwrap();
    let meta = db.get_insider_sync_meta("AAPL").await.unwrap().unwrap();
    assert_eq!(meta.skipped_non_issuer_filings, 3);
    assert!(meta.truncated_by_fetch_cap);

    db.upsert_wiki_spike_audit(&WikiSpikeAuditRecord {
        symbol: "AAPL".into(),
        slug: "Apple_Inc.".into(),
        is_obituary_or_bio: false,
        is_non_company_page: false,
        has_cultural_edits: false,
        has_financial_edits: true,
        edits_7d: 14,
        detail: Some("earnings edit".into()),
        updated_at: 1_700_000_000,
    })
    .await
    .unwrap();
    let audit = db.get_wiki_spike_audit("AAPL").await.unwrap().unwrap();
    assert!(audit.has_financial_edits);
    assert_eq!(audit.edits_7d, 14);
}
