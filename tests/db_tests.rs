#![allow(clippy::unwrap_used, clippy::expect_used)]

use chrono::{Duration, Utc};
use crowd_vs_cash::config::AppConfig;
use crowd_vs_cash::db::Db;
use crowd_vs_cash::db::repo::{
    EPS_SNAPSHOT_RETENTION_DAYS, EarningsRecord, EpsEstimateSnapshotRecord, FilingTextDiffRecord,
    InsiderSyncMetaRecord, InsiderTxRecord, MacroSeriesObservationRecord, RetailChatterRecord,
    SecXbrlQuarterRecord, TextEvidenceRecord, TickerRecord, WikiSpikeAuditRecord,
};
use crowd_vs_cash::service::{SnapshotMetrics, TickerSnapshot};

mod common;

#[tokio::test]
async fn fresh_database_matches_squashed_initial_schema() {
    let db = common::db().await;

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
            "edgar_filing_text_diffs",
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
            "ticker_snapshots",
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
            "idx_eps_snapshots_captured_date",
            "idx_evidence_symbol_time",
            "idx_insider_symbol_trade_usd",
            "idx_pred_link_time",
            "idx_raw_http_cache_expires",
            "idx_retail_chatter_source_date",
            "idx_retail_chatter_symbol_date",
            "idx_sec_xbrl_symbol_end",
            "idx_ticker_snapshots_symbol_date",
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
async fn ticker_snapshots_upsert_daily_rows_query_baselines_and_retain_long_history() {
    let db = common::db().await;
    for day in 1..=25 {
        let date = format!("2026-01-{day:02}");
        let snapshot = TickerSnapshot::new(
            "ACME".into(),
            date.clone(),
            format!("{date}T12:00:00Z"),
            Default::default(),
            SnapshotMetrics {
                pe_ttm: Some(f64::from(day)),
                ..SnapshotMetrics::default()
            },
        );
        db.upsert_snapshot(&snapshot.to_record()).await.unwrap();
    }

    let latest = db.get_latest_snapshot("ACME").await.unwrap().unwrap();
    assert_eq!(latest.snapshot_date, "2026-01-25");
    let previous = db
        .get_previous_snapshot("ACME", "2026-01-25")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(previous.snapshot_date, "2026-01-24");
    let baseline = db
        .get_snapshot_on_or_before("ACME", "2026-01-10")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(baseline.snapshot_date, "2026-01-10");

    let replacement = TickerSnapshot::new(
        "ACME".into(),
        "2026-01-25".into(),
        "2026-01-25T18:00:00Z".into(),
        Default::default(),
        SnapshotMetrics {
            pe_ttm: Some(99.0),
            ..SnapshotMetrics::default()
        },
    );
    db.upsert_snapshot(&replacement.to_record()).await.unwrap();
    let latest =
        TickerSnapshot::from_record(db.get_latest_snapshot("ACME").await.unwrap().unwrap())
            .unwrap();
    assert_eq!(latest.metrics.pe_ttm, Some(99.0));
    assert_eq!(latest.captured_at, "2026-01-25T18:00:00Z");
    let count: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM ticker_snapshots WHERE symbol = 'ACME'",
                [],
                |row| row.get(0),
            )
        })
        .await
        .unwrap();
    assert_eq!(
        count, 25,
        "daily history must not use the legacy 20-row prune"
    );

    for date in ["2026-01-02", "2026-01-05"] {
        let snapshot = TickerSnapshot::new(
            "WEEK".into(),
            date.to_string(),
            format!("{date}T12:00:00Z"),
            Default::default(),
            SnapshotMetrics::default(),
        );
        db.upsert_snapshot(&snapshot.to_record()).await.unwrap();
    }
    let monday_baseline = db
        .get_previous_snapshot("WEEK", "2026-01-05")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(monday_baseline.snapshot_date, "2026-01-02");
}

#[tokio::test]
async fn macro_series_observations_round_trip_update_and_filter_by_date() {
    let db = common::db().await;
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
    let db = common::db().await;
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
async fn filing_text_diffs_upsert_overwrites_on_pk_and_cascade_deletes() {
    let db = common::db().await;
    db.upsert_ticker(&TickerRecord {
        symbol: "ACME".into(),
        name: "Acme Corp".into(),
        cik: None,
        wiki_slug: None,
        added_at: 1,
    })
    .await
    .unwrap();

    let row = |accession: &str, added: i64| FilingTextDiffRecord {
        symbol: "ACME".into(),
        form: "10-K".into(),
        period_key: "FY2025".into(),
        item_code: "risk_factors".into(),
        accession_no: accession.into(),
        prev_accession: Some("0000".into()),
        filing_date: "2025-02-15".into(),
        added_paragraphs: added,
        removed_paragraphs: 2,
        jaccard_churn: Some(0.75),
        risk_keywords: Some("going concern".into()),
        excerpt: None,
        extraction_confidence: "full".into(),
        provenance_json: "{}".into(),
        updated_at: Utc::now().timestamp(),
    };

    db.upsert_filing_text_diffs(&[row("0001", 3)])
        .await
        .unwrap();
    db.upsert_filing_text_diffs(&[row("0002", 5)])
        .await
        .unwrap();
    let rows = db.list_filing_text_diffs("ACME", 10).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].accession_no, "0002");
    assert_eq!(rows[0].added_paragraphs, 5);
    assert_eq!(rows[0].jaccard_churn, Some(0.75));

    // FK cascade: deleting the ticker removes its diff rows.
    assert!(db.delete_ticker("ACME").await.unwrap());
    assert!(
        db.list_filing_text_diffs("ACME", 10)
            .await
            .unwrap()
            .is_empty()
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
        conn.execute(
            "INSERT INTO dossier_snapshots (symbol, scanned_at_utc, schema_version, snapshot_json)
             VALUES ('NVDA', '2026-01-01T00:00:00Z', '1', '{\"legacy\":true}')",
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
    assert_eq!(version, 11);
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
    let legacy_snapshot: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT snapshot_json FROM dossier_snapshots WHERE symbol = 'NVDA'",
                [],
                |row| row.get(0),
            )
        })
        .await
        .unwrap();
    assert_eq!(legacy_snapshot, "{\"legacy\":true}");
    drop(db);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("db-wal"));
    let _ = std::fs::remove_file(path.with_extension("db-shm"));
}

#[tokio::test]
async fn version_seven_database_gains_ticker_snapshots_without_losing_legacy_rows() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "cvc-snapshot-migration-{}-{unique}.db",
        std::process::id()
    ));
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        for migration in [
            include_str!("../migrations/0001_initial.sql"),
            include_str!("../migrations/0002_text_evidence_symbol_key.sql"),
            include_str!("../migrations/0003_performance_indexes.sql"),
            include_str!("../migrations/0004_event_link_urls.sql"),
            include_str!("../migrations/0005_macro_series_observations.sql"),
            include_str!("../migrations/0006_macro_upgrade.sql"),
            include_str!("../migrations/0007_sync_indexes.sql"),
        ] {
            conn.execute_batch(migration).unwrap();
        }
        conn.execute_batch(
            "INSERT INTO tickers (symbol, name, added_at) VALUES ('NVDA', 'Nvidia', 1);
             INSERT INTO dossier_snapshots (symbol, scanned_at_utc, schema_version, snapshot_json)
             VALUES ('NVDA', '2026-01-01T00:00:00Z', '1', '{\"legacy\":true}');",
        )
        .unwrap();
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 7);
    }

    let db = Db::open(&path).await.unwrap();
    let (version, legacy_snapshot): (i64, String) = db
        .with_conn(|conn| {
            let version = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
            let legacy_snapshot = conn.query_row(
                "SELECT snapshot_json FROM dossier_snapshots WHERE symbol = 'NVDA'",
                [],
                |row| row.get(0),
            )?;
            Ok((version, legacy_snapshot))
        })
        .await
        .unwrap();
    assert_eq!(version, 11);
    assert_eq!(legacy_snapshot, "{\"legacy\":true}");
    assert!(db.get_latest_snapshot("NVDA").await.unwrap().is_none());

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
    assert_eq!(version, 11);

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

    let unlinked = db.deactivate_event_link("NVDA", "KXNVDA").await.unwrap();
    assert!(unlinked.is_some());
    assert_eq!(db.list_event_links("NVDA").await.unwrap().len(), 0);
    assert!(
        db.deactivate_event_link("NVDA", "KXNVDA")
            .await
            .unwrap()
            .is_none()
    );

    drop(db);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("db-wal"));
    let _ = std::fs::remove_file(path.with_extension("db-shm"));
}

#[tokio::test]
async fn snapshots_and_text_evidence_have_bounded_retention() {
    let db = common::db().await;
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
    let db = common::db().await;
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
    let db = common::db().await;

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
async fn version_six_database_gains_sync_indexes_without_data_loss() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "cvc-sync-index-migration-{}-{unique}.db",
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
        conn.execute_batch(include_str!("../migrations/0006_macro_upgrade.sql"))
            .unwrap();
        conn.execute(
            "INSERT INTO tickers (symbol, name, added_at) VALUES ('NVDA', 'Nvidia', 1)",
            [],
        )
        .unwrap();
    }

    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.list_tickers().await.unwrap()[0].symbol, "NVDA");
    let (version, eps_plan, insider_plan, old_index_exists): (i64, String, String, bool) = db
        .with_conn(|conn| {
            let version = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
            let mut eps = conn.prepare(
                "EXPLAIN QUERY PLAN DELETE FROM eps_estimate_snapshots WHERE captured_date < '2026-01-01'",
            )?;
            let eps_plan = eps
                .query_map([], |row| row.get::<_, String>(3))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .join("\n");
            let mut insider = conn.prepare(
                "EXPLAIN QUERY PLAN SELECT accession_no FROM insider_transactions
                 WHERE symbol = 'NVDA' AND trade_date >= '2026-01-01'
                 ORDER BY trade_date DESC, usd_value DESC",
            )?;
            let insider_plan = insider
                .query_map([], |row| row.get::<_, String>(3))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .join("\n");
            let old_index_exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = 'idx_insider_symbol_date')",
                [],
                |row| row.get(0),
            )?;
            Ok((version, eps_plan, insider_plan, old_index_exists))
        })
        .await
        .unwrap();
    assert_eq!(version, 11);
    assert!(!old_index_exists);
    assert!(
        eps_plan.contains("idx_eps_snapshots_captured_date"),
        "{eps_plan}"
    );
    assert!(
        insider_plan.contains("idx_insider_symbol_trade_usd"),
        "{insider_plan}"
    );
    assert!(!insider_plan.contains("USE TEMP B-TREE"), "{insider_plan}");

    drop(db);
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

#[tokio::test]
async fn delete_ticker_removes_non_fk_chatter_and_eps_rows_alongside_cascaded_tables() {
    let db = common::db().await;
    let now = Utc::now().timestamp();

    for (symbol, name) in [("NVDA", "Nvidia"), ("AAPL", "Apple")] {
        db.upsert_ticker(&TickerRecord {
            symbol: symbol.into(),
            name: name.into(),
            cik: None,
            wiki_slug: None,
            added_at: now,
        })
        .await
        .unwrap();
        db.upsert_wiki_views(symbol, &[("2026-12-01".into(), 10_000)])
            .await
            .unwrap();
        db.upsert_retail_chatter_daily(&[RetailChatterRecord {
            symbol: symbol.into(),
            trade_date: "2026-12-01".into(),
            source: "apewisdom".into(),
            rank: Some(1),
            rank_24h_ago: Some(2),
            mentions_24h: Some(150),
            mentions_24h_ago: Some(120),
            upvotes_24h: Some(500),
            updated_at: now,
        }])
        .await
        .unwrap();
        db.upsert_eps_estimate_snapshots(&[EpsEstimateSnapshotRecord {
            symbol: symbol.into(),
            target_period: "2027Q1".into(),
            captured_date: "2026-12-01".into(),
            eps_estimate: 1.50,
            revenue_est: Some(40_000_000_000.0),
        }])
        .await
        .unwrap();
        let snap = TickerSnapshot::new(
            symbol.into(),
            "2026-12-01".into(),
            "2026-12-01T12:00:00Z".into(),
            Default::default(),
            SnapshotMetrics::default(),
        );
        db.upsert_snapshot(&snap.to_record()).await.unwrap();
    }
    db.upsert_retail_chatter_daily(&[RetailChatterRecord {
        symbol: "ORCL".into(),
        trade_date: "2026-12-01".into(),
        source: "apewisdom".into(),
        rank: Some(5),
        rank_24h_ago: Some(6),
        mentions_24h: Some(80),
        mentions_24h_ago: Some(70),
        upvotes_24h: Some(200),
        updated_at: now,
    }])
    .await
    .unwrap();
    db.upsert_eps_estimate_snapshots(&[EpsEstimateSnapshotRecord {
        symbol: "ORCL".into(),
        target_period: "2027Q1".into(),
        captured_date: "2026-12-01".into(),
        eps_estimate: 2.05,
        revenue_est: None,
    }])
    .await
    .unwrap();
    db.cache_put("test:nvda:keep", "{\"ok\":true}", 3600)
        .await
        .unwrap();

    assert!(db.delete_ticker("NVDA").await.unwrap());
    assert!(!db.delete_ticker("NVDA").await.unwrap());
    assert!(!db.delete_ticker("ORCL").await.unwrap());

    assert!(db.get_ticker("NVDA").await.unwrap().is_none());
    assert!(
        db.get_daily_metrics("NVDA", "2020-01-01")
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        db.get_retail_chatter_daily("NVDA", "2020-01-01")
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        db.get_eps_estimate_snapshots("NVDA", "2027Q1")
            .await
            .unwrap()
            .is_empty()
    );
    assert!(db.get_latest_snapshot("NVDA").await.unwrap().is_none());

    assert!(db.get_ticker("AAPL").await.unwrap().is_some());
    assert!(db.get_latest_snapshot("AAPL").await.unwrap().is_some());
    assert_eq!(
        db.get_daily_metrics("AAPL", "2020-01-01")
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        db.get_retail_chatter_daily("AAPL", "2020-01-01")
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        db.get_eps_estimate_snapshots("AAPL", "2027Q1")
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        db.get_retail_chatter_daily("ORCL", "2020-01-01")
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        db.get_eps_estimate_snapshots("ORCL", "2027Q1")
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        db.cache_get("test:nvda:keep", false)
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn sync_prunes_old_eps_estimate_snapshots_and_handles_empty_prune_safely() {
    let db = common::db().await;
    let cfg = AppConfig {
        finnhub_api_key: None,
        ..AppConfig::default()
    };
    let svc = common::svc_with_config(cfg, db.clone());

    let today_dt = Utc::now().date_naive();
    let today = today_dt.format("%Y-%m-%d").to_string();
    let stale_date = (today_dt - Duration::days(EPS_SNAPSHOT_RETENTION_DAYS + 30))
        .format("%Y-%m-%d")
        .to_string();
    let recent_date = (today_dt - Duration::days(10))
        .format("%Y-%m-%d")
        .to_string();

    // Seed ApeWisdom cache so sync_and_status runs offline without network calls.
    for page in 1..=2 {
        db.cache_put(
            &format!("apewisdom:all-stocks:{today}:p{page}"),
            r#"{"results":[]}"#,
            3600,
        )
        .await
        .unwrap();
    }

    db.upsert_eps_estimate_snapshots(&[
        EpsEstimateSnapshotRecord {
            symbol: "NVDA".into(),
            target_period: "2027Q1".into(),
            captured_date: stale_date,
            eps_estimate: 1.10,
            revenue_est: None,
        },
        EpsEstimateSnapshotRecord {
            symbol: "NVDA".into(),
            target_period: "2027Q1".into(),
            captured_date: recent_date.clone(),
            eps_estimate: 1.35,
            revenue_est: Some(45_000_000_000.0),
        },
    ])
    .await
    .unwrap();

    let first = svc.sync_and_status(None, false).await.unwrap();
    assert!(first.source_errors.is_empty(), "{:?}", first.source_errors);
    let kept = db
        .get_eps_estimate_snapshots("NVDA", "2027Q1")
        .await
        .unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].captured_date, recent_date);

    // Second sync prunes 0 rows and must succeed cleanly.
    let second = svc.sync_and_status(None, false).await.unwrap();
    assert!(
        second.source_errors.is_empty(),
        "{:?}",
        second.source_errors
    );
    assert_eq!(
        db.get_eps_estimate_snapshots("NVDA", "2027Q1")
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn audit_xbrl_upsert_updates_ev_components_and_clears_stale_fields_on_conflict() {
    let db = common::db().await;
    let now = Utc::now().timestamp();
    db.upsert_ticker(&TickerRecord {
        symbol: "JPM".into(),
        name: "JPMorgan Chase".into(),
        cik: Some("0000019617".into()),
        wiki_slug: None,
        added_at: now,
    })
    .await
    .unwrap();

    // Initial insert (simulating pre-0010 row with NULL preferred/minority and a stale field).
    let mut row = SecXbrlQuarterRecord {
        symbol: "JPM".into(),
        period_end: "2025-12-31".into(),
        fiscal_period: "FY".into(),
        form: "10-K".into(),
        revenue_usd: Some(100_000_000_000.0),
        eps_diluted: Some(15.0),
        operating_income_usd: None,
        da_usd: None,
        net_income_usd: Some(50_000_000_000.0),
        ocf_usd: None,
        capex_usd: None,
        buybacks_usd: None,
        cash_st_inv_usd: Some(500_000_000_000.0),
        total_debt_usd: Some(400_000_000_000.0),
        preferred_stock_usd: None,
        minority_interest_usd: None,
        equity_usd: Some(320_000_000_000.0),
        diluted_shares: Some(2_800_000_000.0),
        total_assets_usd: None,
        current_assets_usd: None,
        current_liabilities_usd: None,
        accounts_receivable_usd: None,
        inventory_usd: Some(999_000.0),
        ppe_net_usd: None,
        goodwill_intangibles_usd: None,
        operating_lease_liability_usd: None,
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
        accession_no: Some("0000019617-26-000001".into()),
        fact_provenance_json: Some("{\"inventory\":\"old\"}".into()),
        currency: Some("USD".into()),
        filed_date: Some("2026-02-15".into()),
        updated_at: now,
    };
    db.upsert_sec_xbrl_quarters(&[row.clone()]).await.unwrap();

    // Conflict update: populates preferred/minority and drops stale inventory.
    row.preferred_stock_usd = Some(27_000_000_000.0);
    row.minority_interest_usd = Some(1_500_000_000.0);
    row.inventory_usd = None;
    row.fact_provenance_json = Some("{\"preferred_stock\":\"us-gaap:PreferredStockValue\"}".into());
    row.updated_at = now + 10;
    db.upsert_sec_xbrl_quarters(&[row]).await.unwrap();

    let stored = db.get_sec_xbrl_quarters("JPM", 4).await.unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(
        stored[0].preferred_stock_usd,
        Some(27_000_000_000.0),
        "preferred_stock_usd must update on ON CONFLICT"
    );
    assert_eq!(
        stored[0].minority_interest_usd,
        Some(1_500_000_000.0),
        "minority_interest_usd must update on ON CONFLICT"
    );
    assert_eq!(
        stored[0].inventory_usd, None,
        "stale field must clear to NULL on full XBRL re-upsert"
    );
}

#[tokio::test]
async fn audit_dual_class_tickers_keep_independent_insider_transactions() {
    let db = common::db().await;
    let now = Utc::now().timestamp();
    for (sym, name) in [("GOOG", "Alphabet Class C"), ("GOOGL", "Alphabet Class A")] {
        db.upsert_ticker(&TickerRecord {
            symbol: sym.into(),
            name: name.into(),
            cik: Some("0001652044".into()),
            wiki_slug: None,
            added_at: now,
        })
        .await
        .unwrap();
    }

    let make_tx = |sym: &str| InsiderTxRecord {
        accession_no: "0001652044-26-000123".into(),
        line_idx: 0,
        symbol: sym.into(),
        filing_date: "2026-11-10".into(),
        trade_date: "2026-11-08".into(),
        insider_name: "SUNDAR PICHAI".into(),
        insider_title: "CEO".into(),
        tx_code: "S".into(),
        shares: 10_000.0,
        price: 180.0,
        usd_value: 1_800_000.0,
        is_10b5_1: true,
        is_corporate_insider: true,
        is_ten_pct_owner: false,
        ownership_type: "D".into(),
        nature_of_ownership: None,
        post_tx_shares: Some(200_000.0),
        pre_tx_shares: Some(210_000.0),
        rpt_owner_cik: Some("0001534757".into()),
        is_amendment: false,
        is_plan_flagged: true,
        is_footnote_10b5_1: true,
        is_tax_withholding: false,
    };

    db.replace_insider_transactions_for_symbol("GOOG", "2026-09-01", &[make_tx("GOOG")])
        .await
        .unwrap();
    db.replace_insider_transactions_for_symbol("GOOGL", "2026-09-01", &[make_tx("GOOGL")])
        .await
        .unwrap();

    let goog_rows = db
        .get_insider_transactions("GOOG", "2026-09-01")
        .await
        .unwrap();
    let googl_rows = db
        .get_insider_transactions("GOOGL", "2026-09-01")
        .await
        .unwrap();
    assert_eq!(
        goog_rows.len(),
        1,
        "syncing GOOGL must not steal GOOG's Form 4 rows"
    );
    assert_eq!(googl_rows.len(), 1);
}
