use chrono::Utc;
use crowd_vs_cash::db::Db;
use crowd_vs_cash::db::repo::{
    EarningsRecord, InsiderSyncMetaRecord, MacroSeriesObservationRecord, TextEvidenceRecord,
    TickerRecord, WikiSpikeAuditRecord,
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
            "macro_series_observations",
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
            "idx_raw_http_cache_expires",
            "idx_retail_chatter_source_date",
            "idx_retail_chatter_symbol_date",
            "idx_sec_xbrl_symbol_end",
        ]
    );

    let plans: Vec<String> = db
        .with_conn(|conn| {
            let mut plans = Vec::new();
            for sql in [
                "EXPLAIN QUERY PLAN SELECT COUNT(*) FROM raw_http_cache WHERE expires_at > 100",
                "EXPLAIN QUERY PLAN SELECT DISTINCT trade_date FROM retail_chatter_daily WHERE source = 'apewisdom' AND trade_date >= '2026-01-01'",
            ] {
                let mut stmt = conn.prepare(sql)?;
                plans.extend(
                    stmt.query_map([], |row| row.get::<_, String>(3))?
                        .collect::<rusqlite::Result<Vec<_>>>()?,
                );
            }
            Ok(plans)
        })
        .await
        .unwrap();
    assert!(
        plans
            .iter()
            .any(|plan| plan.contains("idx_raw_http_cache_expires")),
        "{plans:?}"
    );
    assert!(
        plans
            .iter()
            .any(|plan| plan.contains("idx_retail_chatter_source_date")),
        "{plans:?}"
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

    let (url_type, url_not_null): (String, i64) = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT type, \"notnull\" FROM pragma_table_info('ticker_event_links') WHERE name = 'url'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
        })
        .await
        .unwrap();
    assert_eq!(url_type, "TEXT");
    assert_eq!(url_not_null, 0);
}

#[tokio::test]
async fn macro_series_observations_round_trip_update_and_filter_by_date() {
    let db = Db::open_in_memory().await.unwrap();
    let row = |date: &str, value, fetched_at| MacroSeriesObservationRecord {
        series_id: "T10Y2Y".into(),
        observation_date: date.into(),
        value,
        fetched_at,
    };
    db.upsert_macro_series_observations(&[
        row("2025-01-08", 0.25, 1),
        row("2025-01-01", 0.10, 1),
        row("2024-01-01", -0.20, 1),
    ])
    .await
    .unwrap();
    db.upsert_macro_series_observations(&[row("2025-01-08", 0.30, 2)])
        .await
        .unwrap();

    let rows = db
        .get_macro_series_observations("T10Y2Y", "2025-01-01")
        .await
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].observation_date, "2025-01-01");
    assert_eq!(rows[1].observation_date, "2025-01-08");
    assert_eq!(rows[1].value, 0.30);
    assert_eq!(rows[1].fetched_at, 2);
    assert!(
        db.get_macro_series_observations("NFCI", "2025-01-01")
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn text_evidence_allows_the_same_article_for_multiple_tickers() {
    let db = Db::open_in_memory().await.unwrap();
    for symbol in ["NVDA", "AMD"] {
        db.upsert_ticker(&TickerRecord {
            symbol: symbol.into(),
            name: symbol.into(),
            cik: None,
            wiki_slug: None,
            added_at: 1,
        })
        .await
        .unwrap();
    }

    for symbol in ["NVDA", "AMD"] {
        db.upsert_text_evidence(&[TextEvidenceRecord {
            id: "shared-article".into(),
            symbol: symbol.into(),
            source: "finnhub".into(),
            published_at: Utc::now().timestamp(),
            title_or_text: "Shared semiconductor story".into(),
            url: Some("https://example.com/shared".into()),
        }])
        .await
        .unwrap();
    }

    for symbol in ["NVDA", "AMD"] {
        let rows = db
            .get_recent_text_evidence(symbol, &["finnhub"], 10)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].symbol, symbol);
    }
    assert!(db.delete_ticker("NVDA").await.unwrap());
    assert_eq!(
        db.get_recent_text_evidence("AMD", &["finnhub"], 10)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn version_one_database_migrates_without_losing_text_evidence() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path =
        std::env::temp_dir().join(format!("cvc-migration-{}-{unique}.db", std::process::id()));
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(include_str!("../migrations/0001_initial.sql"))
            .unwrap();
        conn.pragma_update(None, "user_version", 1_i64).unwrap();
        conn.execute_batch("DROP TABLE eps_estimate_snapshots;")
            .unwrap();
        conn.execute(
            "INSERT INTO tickers (symbol, name, added_at) VALUES ('NVDA', 'Nvidia', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO text_evidence (id, symbol, source, published_at, title_or_text)
             VALUES ('legacy', 'NVDA', 'finnhub', 100, 'Legacy story')",
            [],
        )
        .unwrap();
    }

    let db = Db::open(&path).await.unwrap();
    let rows = db
        .get_recent_text_evidence("NVDA", &["finnhub"], 10)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "legacy");
    let version: i64 = db
        .with_conn(|conn| conn.pragma_query_value(None, "user_version", |row| row.get(0)))
        .await
        .unwrap();
    assert_eq!(version, 6);
    let has_eps_table: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'eps_estimate_snapshots'",
                [],
                |row| row.get(0),
            )
        })
        .await
        .unwrap();
    assert_eq!(has_eps_table, 1);
    drop(db);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("db-wal"));
    let _ = std::fs::remove_file(path.with_extension("db-shm"));
}

#[tokio::test]
async fn version_three_event_links_gain_nullable_urls_without_data_loss() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "cvc-event-link-migration-{}-{unique}.db",
        std::process::id()
    ));
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(include_str!("../migrations/0001_initial.sql"))
            .unwrap();
        conn.execute_batch(include_str!(
            "../migrations/0002_text_evidence_symbol_key.sql"
        ))
        .unwrap();
        conn.execute_batch(include_str!("../migrations/0003_performance_indexes.sql"))
            .unwrap();
        conn.execute_batch(
            "INSERT INTO tickers (symbol, name, added_at) VALUES ('NVDA', 'Nvidia', 1);
             INSERT INTO ticker_event_links
                 (symbol, venue, external_id, title, relation, active)
             VALUES
                 ('NVDA', 'kalshi', 'KXNVDA', 'Nvidia milestone', 'bullish', 1);",
        )
        .unwrap();
    }

    let db = Db::open(&path).await.unwrap();
    let links = db.list_event_links("NVDA").await.unwrap();
    assert_eq!(links.len(), 1);
    assert!(links[0].url.is_none());
    let version: i64 = db
        .with_conn(|conn| conn.pragma_query_value(None, "user_version", |row| row.get(0)))
        .await
        .unwrap();
    assert_eq!(version, 6);

    let linked = db
        .upsert_event_link(
            "NVDA",
            "kalshi",
            "KXNVDA",
            "Nvidia milestone",
            "bullish",
            Some("https://kalshi.com/markets/kxnvda"),
        )
        .await
        .unwrap();
    assert_eq!(
        linked.url.as_deref(),
        Some("https://kalshi.com/markets/kxnvda")
    );
    let unchanged = db
        .upsert_event_link(
            "NVDA",
            "kalshi",
            "KXNVDA",
            "Nvidia milestone",
            "bullish",
            None,
        )
        .await
        .unwrap();
    assert_eq!(unchanged.url, linked.url);
    assert_eq!(db.list_event_links("NVDA").await.unwrap().len(), 1);

    drop(db);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("db-wal"));
    let _ = std::fs::remove_file(path.with_extension("db-shm"));
}

#[tokio::test]
async fn snapshots_and_text_evidence_have_bounded_retention() {
    let db = Db::open_in_memory().await.unwrap();
    db.upsert_ticker(&TickerRecord {
        symbol: "ACME".into(),
        name: "Acme".into(),
        cik: None,
        wiki_slug: None,
        added_at: 1,
    })
    .await
    .unwrap();
    let first = db
        .upsert_event_link("ACME", "kalshi", "KXONE", "One", "macro", None)
        .await
        .unwrap();
    let second = db
        .upsert_event_link("ACME", "kalshi", "KXTWO", "Two", "macro", None)
        .await
        .unwrap();
    let now = Utc::now().timestamp();
    db.insert_prediction_snapshot(second.id, now - 29 * 86_400, 0.4, None, None)
        .await
        .unwrap();
    db.insert_prediction_snapshot(first.id, now - 31 * 86_400, 0.4, None, None)
        .await
        .unwrap();
    db.insert_prediction_snapshot(first.id, now, 0.6, None, None)
        .await
        .unwrap();
    assert_eq!(
        db.get_prediction_snapshots(first.id, 0)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        db.get_prediction_snapshots(second.id, 0)
            .await
            .unwrap()
            .len(),
        1,
        "retention must not prune another link"
    );

    db.upsert_text_evidence(&[
        TextEvidenceRecord {
            id: "old".into(),
            symbol: "ACME".into(),
            source: "finnhub".into(),
            published_at: now - 121 * 86_400,
            title_or_text: "Old".into(),
            url: None,
        },
        TextEvidenceRecord {
            id: "baseline".into(),
            symbol: "ACME".into(),
            source: "finnhub".into(),
            published_at: now - 119 * 86_400,
            title_or_text: "Baseline".into(),
            url: None,
        },
        TextEvidenceRecord {
            id: "old-filing".into(),
            symbol: "ACME".into(),
            source: "sec_filing".into(),
            published_at: now - 181 * 86_400,
            title_or_text: "Old filing".into(),
            url: None,
        },
        TextEvidenceRecord {
            id: "filing-150d".into(),
            symbol: "ACME".into(),
            source: "sec_filing".into(),
            published_at: now - 150 * 86_400,
            title_or_text: "10-K within EDGAR window".into(),
            url: None,
        },
    ])
    .await
    .unwrap();
    let evidence = db
        .get_text_evidence_since("ACME", &["finnhub", "sec_filing"], 0, 10)
        .await
        .unwrap();
    assert_eq!(evidence.len(), 2);
    assert!(evidence.iter().any(|row| row.id == "baseline"));
    assert!(evidence.iter().any(|row| row.id == "filing-150d"));
}

#[tokio::test]
async fn replacing_upcoming_earnings_removes_stale_dates_only_for_that_symbol() {
    let db = Db::open_in_memory().await.unwrap();
    for symbol in ["ACME", "OTHER"] {
        db.upsert_ticker(&TickerRecord {
            symbol: symbol.into(),
            name: symbol.into(),
            cik: None,
            wiki_slug: None,
            added_at: 1,
        })
        .await
        .unwrap();
    }
    let row = |symbol: &str, period: &str, record_type: &str| EarningsRecord {
        symbol: symbol.into(),
        period: period.into(),
        record_type: record_type.into(),
        quarter: Some(4),
        year: Some(2026),
        actual_eps: None,
        estimate_eps: Some(1.25),
        surprise: None,
        surprise_pct: None,
        revenue_estimate: None,
        revenue_actual: None,
        hour: None,
        updated_at: 1,
    };
    db.upsert_earnings_records(&[
        row("ACME", "2026-12-10", "upcoming"),
        row("ACME", "2026-09-10", "surprise"),
        row("OTHER", "2026-12-11", "upcoming"),
    ])
    .await
    .unwrap();

    db.replace_upcoming_earnings_records("ACME", &[row("ACME", "2026-12-18", "upcoming")])
        .await
        .unwrap();
    let acme = db.get_earnings_records("ACME").await.unwrap();
    assert!(
        acme.iter()
            .any(|r| r.period == "2026-12-18" && r.record_type == "upcoming")
    );
    assert!(!acme.iter().any(|r| r.period == "2026-12-10"));
    assert!(acme.iter().any(|r| r.record_type == "surprise"));
    assert_eq!(db.get_earnings_records("OTHER").await.unwrap().len(), 1);

    let invalid = row("ACME", "2026-12-24", "invalid");
    assert!(
        db.replace_upcoming_earnings_records("ACME", &[invalid])
            .await
            .is_err()
    );
    assert!(
        db.get_earnings_records("ACME")
            .await
            .unwrap()
            .iter()
            .any(|r| r.period == "2026-12-18" && r.record_type == "upcoming"),
        "failed replacement must roll back its delete"
    );

    db.replace_upcoming_earnings_records("ACME", &[])
        .await
        .unwrap();
    let acme = db.get_earnings_records("ACME").await.unwrap();
    assert!(acme.iter().all(|r| r.record_type == "surprise"));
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
    let now_ts = Utc::now().timestamp();
    let link = db
        .upsert_event_link(
            "AAPL",
            "kalshi",
            "KXAAPL",
            "Apple > $250",
            "bullish",
            Some("https://kalshi.com/markets/kxaapl"),
        )
        .await
        .unwrap();
    assert_eq!(link.symbol, "AAPL");
    assert_eq!(
        link.url.as_deref(),
        Some("https://kalshi.com/markets/kxaapl")
    );
    assert_eq!(db.list_event_links("AAPL").await.unwrap().len(), 1);

    db.insert_prediction_snapshot(link.id, now_ts - 86_400, 0.45, Some(10_000.0), Some(0.02))
        .await
        .unwrap();
    db.insert_prediction_snapshot(link.id, now_ts, 0.58, Some(15_000.0), Some(0.01))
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
            published_at: now_ts - 86_400,
            title_or_text: "Older headline".into(),
            url: Some("https://example.com/1".into()),
        },
        TextEvidenceRecord {
            id: "ev2".into(),
            symbol: "AAPL".into(),
            source: "sec_filing".into(),
            published_at: now_ts - 3_600,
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
        db.get_text_evidence_since("AAPL", &[], now_ts - 7_200, 10)
            .await
            .unwrap()
            .is_empty()
    );
    let recent = db
        .get_text_evidence_since("AAPL", &["finnhub", "sec_filing"], now_ts - 7_200, 10)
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

#[tokio::test]
async fn concurrent_db_open_runs_migrations_without_errors() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "cvc-concurrent-open-{}-{unique}.db",
        std::process::id()
    ));
    let (r1, r2, r3, r4) = tokio::join!(
        Db::open(&path),
        Db::open(&path),
        Db::open(&path),
        Db::open(&path),
    );
    let d1 = r1.unwrap();
    let d2 = r2.unwrap();
    let d3 = r3.unwrap();
    let d4 = r4.unwrap();
    drop((d1, d2, d3, d4));
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("db-wal"));
    let _ = std::fs::remove_file(path.with_extension("db-shm"));
}

#[tokio::test]
async fn version_five_database_migrates_to_six_normalizing_wtregen_and_adding_detailed_cot() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "cvc-v5-to-v6-migration-{}-{unique}.db",
        std::process::id()
    ));
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(include_str!("../migrations/0001_initial.sql"))
            .unwrap();
        conn.execute_batch(include_str!(
            "../migrations/0002_text_evidence_symbol_key.sql"
        ))
        .unwrap();
        conn.execute_batch(include_str!("../migrations/0003_performance_indexes.sql"))
            .unwrap();
        conn.execute_batch(include_str!("../migrations/0004_event_link_urls.sql"))
            .unwrap();
        conn.execute_batch(include_str!(
            "../migrations/0005_macro_series_observations.sql"
        ))
        .unwrap();
        conn.execute_batch(
            "INSERT INTO macro_series_observations (series_id, observation_date, value, fetched_at)
             VALUES ('WTREGEN', '2026-11-25', 962700.0, 100),
                    ('WTREGEN', '2026-12-02', 945.2, 100);",
        )
        .unwrap();
    }

    let db = Db::open(&path).await.unwrap();
    let rows = db
        .get_macro_series_observations("WTREGEN", "2026-01-01")
        .await
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert!((rows[0].value - 962.7).abs() < 1e-6);
    assert!((rows[1].value - 945.2).abs() < 1e-6);

    drop(db);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("db-wal"));
    let _ = std::fs::remove_file(path.with_extension("db-shm"));
}
