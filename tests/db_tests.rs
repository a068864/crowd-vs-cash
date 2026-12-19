use chrono::{Duration, Utc};
use crowd_vs_cash::config::AppConfig;
use crowd_vs_cash::db::Db;
use crowd_vs_cash::db::repo::{
    EPS_SNAPSHOT_RETENTION_DAYS, EarningsRecord, EpsEstimateSnapshotRecord, FilingTextDiffRecord,
    InsiderSyncMetaRecord, InsiderTxRecord, MacroSeriesObservationRecord, RetailChatterRecord,
    SecXbrlQuarterRecord, TextEvidenceRecord, TickerMetadata, WikiSpikeAuditRecord,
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
            "earnings_records",
            "edgar_filing_text_diffs",
            "eps_estimate_snapshots",
            "equity_daily_prices",
            "insider_sync_meta",
            "insider_transactions",
            "macro_series_observations",
            "market_quotes",
            "prediction_snapshots",
            "raw_http_cache",
            "retail_chatter_daily",
            "sec_acute_events",
            "sec_xbrl_quarters",
            "source_sync_health",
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
            "idx_eps_snapshots_captured_date",
            "idx_equity_daily_prices_sym_date",
            "idx_event_links_symbol_active",
            "idx_evidence_symbol_time",
            "idx_filing_diffs_symbol_date",
            "idx_insider_symbol_filing_date",
            "idx_insider_symbol_trade_usd",
            "idx_pred_link_time",
            "idx_raw_http_cache_expires",
            "idx_retail_chatter_source_date",
            "idx_sec_acute_events_symbol_date",
            "idx_tickers_watched_at",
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
        db.upsert_cached_ticker(&TickerMetadata {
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
    db.upsert_cached_ticker(&TickerMetadata {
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
        ..Default::default()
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

    // Re-upserting the same accession with a subset of sections removes stale sections.
    let mut debt_row = row("0003", 1);
    debt_row.form = "10-Q".into();
    debt_row.period_key = "2026-11-04".into();
    debt_row.item_code = "debt_covenants".into();
    let mut liq_row = debt_row.clone();
    liq_row.item_code = "liquidity".into();
    db.upsert_filing_text_diffs(&[debt_row, liq_row.clone()])
        .await
        .unwrap();
    assert_eq!(
        db.list_filing_text_diffs("ACME", 10)
            .await
            .unwrap()
            .into_iter()
            .filter(|r| r.accession_no == "0003")
            .count(),
        2
    );
    db.upsert_filing_text_diffs(&[liq_row]).await.unwrap();
    let v2_rows: Vec<_> = db
        .list_filing_text_diffs("ACME", 10)
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.accession_no == "0003")
        .collect();
    assert_eq!(v2_rows.len(), 1);
    assert_eq!(v2_rows[0].item_code, "liquidity");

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
async fn event_link_urls_and_deactivation_roundtrip() {
    let db = common::db().await;
    db.upsert_cached_ticker(&TickerMetadata {
        symbol: "NVDA".into(),
        name: "Nvidia".into(),
        cik: None,
        wiki_slug: None,
        added_at: 1,
    })
    .await
    .unwrap();
    let initial = db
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
    assert!(initial.url.is_none());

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
}

#[tokio::test]
async fn snapshots_and_text_evidence_have_bounded_retention() {
    let db = common::db().await;
    db.upsert_cached_ticker(&TickerMetadata {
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
        db.upsert_cached_ticker(&TickerMetadata {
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
    let aapl = TickerMetadata {
        symbol: "AAPL".into(),
        name: "Apple".into(),
        cik: Some("0000320193".into()),
        wiki_slug: Some("Apple_Inc.".into()),
        added_at: 1_700_000_000,
    };
    db.watch_ticker(&aapl, "2026-12-01T00:00:00Z")
        .await
        .unwrap();
    db.watch_ticker(
        &TickerMetadata {
            symbol: "NVDA".into(),
            name: "Nvidia".into(),
            cik: Some("0001045810".into()),
            wiki_slug: Some("Nvidia".into()),
            added_at: 1_700_000_100,
        },
        "2026-12-01T00:00:00Z",
    )
    .await
    .unwrap();

    let fetched = db.get_ticker("AAPL").await.unwrap().unwrap();
    assert_eq!(fetched.name, "Apple");
    assert_eq!(db.list_watched_tickers().await.unwrap().len(), 2);
    assert_eq!(db.list_cached_tickers().await.unwrap().len(), 2);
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
async fn sync_query_plans_use_covering_indexes() {
    let db = common::db().await;
    let (eps_plan, insider_plan, diff_plan): (String, String, String) = db
        .with_conn(|conn| {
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
            let mut diffs = conn.prepare(
                "EXPLAIN QUERY PLAN SELECT accession_no FROM edgar_filing_text_diffs
                 WHERE symbol = 'NVDA'
                 ORDER BY filing_date DESC, priority_score DESC, form ASC, item_code ASC",
            )?;
            let diff_plan = diffs
                .query_map([], |row| row.get::<_, String>(3))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .join("\n");
            Ok((eps_plan, insider_plan, diff_plan))
        })
        .await
        .unwrap();
    assert!(
        eps_plan.contains("idx_eps_snapshots_captured_date"),
        "{eps_plan}"
    );
    assert!(
        insider_plan.contains("idx_insider_symbol_trade_usd"),
        "{insider_plan}"
    );
    assert!(!insider_plan.contains("USE TEMP B-TREE"), "{insider_plan}");
    assert!(
        diff_plan.contains("idx_filing_diffs_symbol_date"),
        "{diff_plan}"
    );
    assert!(!diff_plan.contains("USE TEMP B-TREE"), "{diff_plan}");
}

#[tokio::test]
async fn delete_ticker_removes_non_fk_chatter_and_eps_rows_alongside_cascaded_tables() {
    let db = common::db().await;
    let now = Utc::now().timestamp();

    for (symbol, name) in [("NVDA", "Nvidia"), ("AAPL", "Apple")] {
        db.upsert_cached_ticker(&TickerMetadata {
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
        db.with_conn(move |conn| {
            conn.execute(
                "INSERT INTO source_sync_health (
                     scope, source_name, last_good_sync_utc, last_failure_utc, failure_kind, failure_detail
                 ) VALUES (?1, 'finnhub_quote', NULL, '2026-12-01T12:00:00Z', 'upstream_http_error', 'HTTP 500')",
                rusqlite::params![symbol],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    }
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO source_sync_health (
                 scope, source_name, last_good_sync_utc, last_failure_utc, failure_kind, failure_detail
             ) VALUES ('macro', 'fred', NULL, '2026-12-01T12:00:00Z', 'timeout', 'timeout')",
            [],
        )?;
        Ok(())
    })
    .await
    .unwrap();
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
    let count_health = |scope: &'static str| {
        let db = db.clone();
        async move {
            db.with_conn(move |conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM source_sync_health WHERE scope = ?1 AND failure_kind IS NOT NULL",
                    rusqlite::params![scope],
                    |r| r.get::<_, i64>(0),
                )
            })
            .await
            .unwrap()
        }
    };
    assert_eq!(
        count_health("NVDA").await,
        0,
        "delete_ticker must remove source_sync_health rows for NVDA"
    );
    assert_eq!(count_health("AAPL").await, 1);
    assert_eq!(count_health("macro").await, 1);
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
    db.upsert_cached_ticker(&TickerMetadata {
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
        basic_shares: None,
        diluted_shares: Some(2_800_000_000.0),
        tax_expense_usd: None,
        pretax_income_usd: None,
        total_assets_usd: None,
        current_assets_usd: None,
        current_liabilities_usd: None,
        accounts_receivable_usd: None,
        inventory_usd: Some(999_000.0),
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
        accession_no: Some("0000019617-26-000001".into()),
        fact_provenance_json: Some("{\"inventory\":\"old\"}".into()),
        currency: Some("USD".into()),
        filed_date: Some("2026-02-15".into()),
        first_filed_date: Some("2026-02-15".into()),
        effective_filed_date: "2026-02-15".into(),
        real_estate_gain_on_sale_usd: None,
        repurchased_shares: None,
        commercial_paper_usd: None,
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
        db.upsert_cached_ticker(&TickerMetadata {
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
        ..Default::default()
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

#[tokio::test]
async fn migration_0001_to_0002_preserves_data_and_enforces_check_constraints() {
    use crowd_vs_cash::db::repo::{Form4TxClass, LinkBasis};

    let uniq = format!(
        "cvc_mig_0001_to_0002_{}_{}.db",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    );
    let db_path = std::env::temp_dir().join(&uniq);
    let _ = std::fs::remove_file(&db_path);

    // 1. Seed a genuine v1 (0001_initial.sql) SQLite database with legacy rows.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(include_str!("../migrations/0001_initial.sql"))
            .unwrap();
        let ver: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(ver, 1);

        conn.execute(
            "INSERT INTO tickers (symbol, name, cik, added_at) VALUES ('AAPL', 'Apple Inc', '0000320193', 1000)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO insider_transactions (accession_no, line_idx, symbol, filing_date, trade_date, insider_name, insider_title, tx_code, shares, price, usd_value, is_10b5_1)
             VALUES
             ('acc-1', 0, 'AAPL', '2026-10-01', '2026-09-30', 'TIM COOK', 'CEO', 'S', 1000.0, 200.0, 200000.0, 1),
             ('acc-2', 0, 'AAPL', '2026-10-02', '2026-10-01', 'TIM COOK', 'CEO', 'F', 500.0, 200.0, 100000.0, 0),
             ('acc-3', 0, 'AAPL', '2026-10-03', '2026-10-02', 'ART LEVINSON', 'Director', 'P', 250.0, 200.0, 50000.0, 0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO ticker_event_links (symbol, venue, external_id, title, relation, active)
             VALUES ('AAPL', 'kalshi', 'KXAAPL', 'Apple test', 'bullish', 1)",
            [],
        )
        .unwrap();
        let link_id: i64 = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO prediction_snapshots (link_id, captured_at, yes_prob, volume_usd, spread)
             VALUES (?1, 1000, 0.55, 25000.0, 0.02)",
            rusqlite::params![link_id],
        )
        .unwrap();
    }

    // 2. Open through Db::open -> runs 0002 migration automatically.
    let db = Db::open(&db_path).await.unwrap();

    let (ver, txs, link) = db
        .with_conn(|conn| {
            let ver: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
            let mut stmt = conn.prepare(
                "SELECT tx_code, tx_class FROM insider_transactions WHERE symbol = 'AAPL' ORDER BY accession_no ASC",
            )?;
            let txs: Vec<(String, String)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let link_basis: String = conn.query_row(
                "SELECT link_basis FROM ticker_event_links WHERE external_id = 'KXAAPL'",
                [],
                |r| r.get(0),
            )?;
            Ok((ver, txs, link_basis))
        })
        .await
        .unwrap();

    assert_eq!(ver, 11, "Db::open must migrate to latest schema v11");
    assert_eq!(
        txs,
        vec![
            (
                "S".to_string(),
                Form4TxClass::Planned10b51Sell.as_str().to_string()
            ),
            (
                "F".to_string(),
                Form4TxClass::TaxWithholding.as_str().to_string()
            ),
            (
                "P".to_string(),
                Form4TxClass::DiscretionaryOpenMarketBuy
                    .as_str()
                    .to_string()
            ),
        ]
    );
    assert_eq!(link, LinkBasis::MacroProxy.as_str());

    // 3. Verify SQLite CHECK constraints reject invalid enum strings.
    let check_errs = db
        .with_conn(|conn| {
            let bad_tx = conn.execute(
                "INSERT INTO insider_transactions (accession_no, line_idx, symbol, filing_date, trade_date, insider_name, insider_title, tx_code, tx_class, shares, price, usd_value, is_10b5_1)
                 VALUES ('bad-tx', 0, 'AAPL', '2026-10-05', '2026-10-04', 'X', 'CEO', 'P', 'bogus_class', 1.0, 1.0, 1.0, 0)",
                [],
            );
            let bad_ev = conn.execute(
                "INSERT INTO sec_acute_events (symbol, accession_no, event_kind, form, filing_date, updated_at)
                 VALUES ('AAPL', 'bad-ev', 'bogus_kind', '8-K', '2026-10-05', 1000)",
                [],
            );
            let bad_basis = conn.execute(
                "INSERT INTO ticker_event_links (symbol, venue, external_id, title, relation, link_basis, active)
                 VALUES ('AAPL', 'kalshi', 'KXBAD', 'Bad', 'bullish', 'bogus_basis', 1)",
                [],
            );
            Ok((
                bad_tx.unwrap_err().to_string(),
                bad_ev.unwrap_err().to_string(),
                bad_basis.unwrap_err().to_string(),
            ))
        })
        .await
        .unwrap();

    assert!(
        check_errs.0.contains("CHECK constraint failed"),
        "CHECK constraint must reject invalid tx_class: {}",
        check_errs.0
    );
    assert!(
        check_errs.1.contains("CHECK constraint failed"),
        "CHECK constraint must reject invalid event_kind: {}",
        check_errs.1
    );
    assert!(
        check_errs.2.contains("CHECK constraint failed"),
        "CHECK constraint must reject invalid link_basis: {}",
        check_errs.2
    );

    // 4. Verify older 8-K Item 4.02 survives 30 newer Form 144 notices in 90d window (LIMIT 200).
    let mut bulk = Vec::new();
    bulk.push(crowd_vs_cash::db::repo::SecAcuteEventRecord {
        symbol: "AAPL".into(),
        accession_no: "0001-26-000001".into(),
        event_kind: crowd_vs_cash::db::repo::SecAcuteEventKind::Item402NonRelianceRestatement,
        form: "8-K".into(),
        item_code: Some("4.02".into()),
        filing_date: "2026-10-10".into(),
        acceptance_datetime: None,
        updated_at: 1000,
        ..Default::default()
    });
    for i in 1..=30 {
        bulk.push(crowd_vs_cash::db::repo::SecAcuteEventRecord {
            symbol: "AAPL".into(),
            accession_no: format!("0001-26-100{i:03}"),
            event_kind: crowd_vs_cash::db::repo::SecAcuteEventKind::Form144PlannedSale,
            form: "144".into(),
            item_code: None,
            filing_date: "2026-11-20".into(),
            acceptance_datetime: None,
            updated_at: 2000,
            ..Default::default()
        });
    }
    db.upsert_sec_acute_events(&bulk).await.unwrap();
    let fetched = db
        .list_sec_acute_events("AAPL", "2026-09-01", 200)
        .await
        .unwrap();
    assert_eq!(fetched.len(), 31);
    assert!(
        fetched.iter().any(|e| {
            e.event_kind
                == crowd_vs_cash::db::repo::SecAcuteEventKind::Item402NonRelianceRestatement
        }),
        "older 8-K 4.02 shock must not be evicted by newer Form 144 notices"
    );

    drop(db);
    let _ = std::fs::remove_file(&db_path);
}

#[tokio::test]
async fn v2_database_migrates_to_v3_and_upgrades_filing_diff_index() {
    let uniq = format!(
        "cvc_v2_to_v3_test_{}_{}.db",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    );
    let db_path = std::env::temp_dir().join(&uniq);
    let _ = std::fs::remove_file(&db_path);

    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(include_str!("../migrations/0001_initial.sql"))
            .unwrap();
        conn.execute_batch(include_str!(
            "../migrations/0002_high_precision_monitor.sql"
        ))
        .unwrap();
        let ver: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(ver, 2);
    }

    let db = Db::open(&db_path).await.unwrap();
    let (ver, diff_plan): (i64, String) = db
        .with_conn(|conn| {
            let ver: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
            let mut diffs = conn.prepare(
                "EXPLAIN QUERY PLAN SELECT accession_no FROM edgar_filing_text_diffs
                 WHERE symbol = 'NVDA'
                 ORDER BY filing_date DESC, priority_score DESC, form ASC, item_code ASC",
            )?;
            let diff_plan = diffs
                .query_map([], |row| row.get::<_, String>(3))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .join("\n");
            Ok((ver, diff_plan))
        })
        .await
        .unwrap();

    assert_eq!(ver, 11, "Db::open must migrate to latest schema v11");
    assert!(
        diff_plan.contains("idx_filing_diffs_symbol_date"),
        "{diff_plan}"
    );
    assert!(!diff_plan.contains("USE TEMP B-TREE"), "{diff_plan}");

    drop(db);
    let _ = std::fs::remove_file(&db_path);
}

#[tokio::test]
async fn migration_0003_to_0004_preserves_valid_watchlist_and_excludes_ghosts_and_sentinels() {
    let uniq = format!(
        "cvc_v3_to_v4_test_{}_{}.db",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    );
    let db_path = std::env::temp_dir().join(&uniq);
    let _ = std::fs::remove_file(&db_path);

    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(include_str!("../migrations/0001_initial.sql"))
            .unwrap();
        conn.execute_batch(include_str!(
            "../migrations/0002_high_precision_monitor.sql"
        ))
        .unwrap();
        conn.execute_batch(include_str!("../migrations/0003_filing_diff_index.sql"))
            .unwrap();
        let ver: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(ver, 3);

        conn.execute(
            "INSERT INTO tickers (symbol, name, cik, wiki_slug, added_at)
             VALUES
             ('AAPL', 'Apple', '0000320193', 'Apple_Inc.', 1700000000),
             ('EA', 'EA', NULL, NULL, 1700000100),
             ('__MACRO__', 'US Macro Regime', NULL, NULL, 1700000200)",
            [],
        )
        .unwrap();
    }

    let db = Db::open(&db_path).await.unwrap();
    let (ver, has_idx): (i64, bool) = db
        .with_conn(|conn| {
            let ver: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_tickers_watched_at'",
                [],
                |r| r.get(0),
            )?;
            Ok((ver, count == 1))
        })
        .await
        .unwrap();

    assert_eq!(ver, 11, "Db::open must migrate to latest schema v11");
    assert!(
        has_idx,
        "idx_tickers_watched_at must exist after v4 migration"
    );

    let watched = db.list_watched_tickers().await.unwrap();
    assert_eq!(watched.len(), 1);
    assert_eq!(watched[0].symbol, "AAPL");
    assert_eq!(
        watched[0].watched_at.as_deref(),
        Some("2023-11-14T22:13:20Z")
    );

    let ghost = db.get_ticker("EA").await.unwrap().unwrap();
    assert_eq!(ghost.watched_at, None);

    let macro_row = db.get_ticker("__MACRO__").await.unwrap().unwrap();
    assert_eq!(macro_row.watched_at, None);

    drop(db);
    let _ = std::fs::remove_file(&db_path);
}

#[tokio::test]
async fn ticker_cache_and_watchlist_repository_separation() {
    let db = common::db().await;

    // 1. Cached-only insert leaves watched_at = None and is excluded from list_watched_tickers.
    let foo = TickerMetadata {
        symbol: "FOO".into(),
        name: "Foo Corp".into(),
        cik: Some("0000123456".into()),
        wiki_slug: None,
        added_at: 1_700_000_000,
    };
    db.upsert_cached_ticker(&foo).await.unwrap();
    let cached = db.get_ticker("FOO").await.unwrap().unwrap();
    assert_eq!(cached.watched_at, None);
    assert!(!cached.is_watched());
    assert!(db.list_watched_tickers().await.unwrap().is_empty());

    // 2. watch_ticker promotes cached -> watched and preserves original watched_at on updates.
    let watched = db.watch_ticker(&foo, "2026-12-01T10:00:00Z").await.unwrap();
    assert_eq!(watched.watched_at.as_deref(), Some("2026-12-01T10:00:00Z"));
    assert!(watched.is_watched());

    let updated = db
        .watch_ticker(
            &TickerMetadata {
                wiki_slug: Some("Foo_Corp".into()),
                ..foo.clone()
            },
            "2026-12-02T12:00:00Z",
        )
        .await
        .unwrap();
    assert_eq!(updated.wiki_slug.as_deref(), Some("Foo_Corp"));
    assert_eq!(
        updated.watched_at.as_deref(),
        Some("2026-12-01T10:00:00Z"),
        "repeat watch_ticker must preserve original watched_at"
    );

    // 3. upsert_cached_ticker on a watched row refreshes metadata without clearing watched_at.
    db.upsert_cached_ticker(&TickerMetadata {
        name: "Foo Holdings Inc".into(),
        ..foo.clone()
    })
    .await
    .unwrap();
    let still_watched = db.get_ticker("FOO").await.unwrap().unwrap();
    assert_eq!(still_watched.name, "Foo Holdings Inc");
    assert_eq!(
        still_watched.watched_at.as_deref(),
        Some("2026-12-01T10:00:00Z")
    );

    // 4. unwatch_ticker demotes cleanly while preserving cached snapshots/EPS rows.
    let snap = TickerSnapshot::new(
        "FOO".into(),
        "2026-12-01".into(),
        "2026-12-01T12:00:00Z".into(),
        Default::default(),
        SnapshotMetrics::default(),
    );
    db.upsert_snapshot(&snap.to_record()).await.unwrap();
    assert!(db.unwatch_ticker("FOO").await.unwrap());
    assert!(!db.unwatch_ticker("FOO").await.unwrap());
    assert!(db.list_watched_tickers().await.unwrap().is_empty());
    assert_eq!(
        db.get_ticker("FOO").await.unwrap().unwrap().watched_at,
        None
    );
    assert!(db.get_latest_snapshot("FOO").await.unwrap().is_some());
}

#[tokio::test]
async fn pit_valuation_columns_and_delete_ticker_cleanup() {
    let db = common::db().await;
    let now = Utc::now().timestamp();

    for sym in ["DELT", "KEEP"] {
        db.upsert_cached_ticker(&TickerMetadata {
            symbol: sym.into(),
            name: format!("{sym} Corp"),
            cik: Some("0000000001".into()),
            wiki_slug: None,
            added_at: now,
        })
        .await
        .unwrap();
    }

    let xbrl = SecXbrlQuarterRecord {
        symbol: "DELT".into(),
        period_end: "2023-01-31".into(),
        fiscal_period: "FY".into(),
        form: "10-K".into(),
        filed_date: Some("2025-02-26".into()),
        first_filed_date: Some("2023-02-24".into()),
        updated_at: now,
        ..Default::default()
    };
    db.upsert_sec_xbrl_quarters(&[xbrl]).await.unwrap();
    let got_xbrl = db.get_sec_xbrl_quarters("DELT", 4).await.unwrap();
    assert_eq!(got_xbrl.len(), 1);
    assert_eq!(got_xbrl[0].first_filed_date.as_deref(), Some("2023-02-24"));
    assert_eq!(got_xbrl[0].filed_date.as_deref(), Some("2025-02-26"));

    let prices = vec![
        crowd_vs_cash::db::repo::EquityDailyPriceRecord {
            symbol: "DELT".into(),
            trade_date: "2021-01-04".into(),
            close_usd: 13.10,
            adj_close_usd: Some(13.05),
            split_factor: 40.0,
            source: "yahoo".into(),
            updated_at: now,
        },
        crowd_vs_cash::db::repo::EquityDailyPriceRecord {
            symbol: "KEEP".into(),
            trade_date: "2021-01-04".into(),
            close_usd: 50.0,
            adj_close_usd: Some(50.0),
            split_factor: 1.0,
            source: "yahoo".into(),
            updated_at: now,
        },
    ];
    db.upsert_equity_daily_prices(&prices).await.unwrap();
    let delt_px = db.get_equity_daily_prices("DELT", 10).await.unwrap();
    assert_eq!(delt_px.len(), 1);
    assert!((delt_px[0].split_factor - 40.0).abs() < 1e-9);

    assert!(db.delete_ticker("DELT").await.unwrap());
    assert!(
        db.get_equity_daily_prices("DELT", 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        db.get_equity_daily_prices("KEEP", 10).await.unwrap().len(),
        1
    );
}

#[tokio::test]
async fn v8_to_v9_migration_adds_repurchased_cp_and_distress_columns() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let db_path = std::env::temp_dir().join(format!("cvc_v8_to_v9_{nanos}.sqlite"));
    let _ = std::fs::remove_file(&db_path);

    // Seed an isolated SQLite DB at schema v8 with an existing row in each migrated table.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "
            CREATE TABLE tickers (
                symbol TEXT PRIMARY KEY, name TEXT NOT NULL, cik TEXT,
                wiki_slug TEXT, added_at INTEGER NOT NULL
            );
            CREATE TABLE sec_xbrl_quarters (
                symbol TEXT NOT NULL, period_end TEXT NOT NULL, fiscal_period TEXT NOT NULL,
                form TEXT, filed_date TEXT, accession_no TEXT,
                revenue_usd REAL, ocf_usd REAL, capex_usd REAL, sbc_usd REAL,
                net_income_usd REAL, eps_diluted REAL, da_usd REAL, operating_income_usd REAL,
                cash_st_inv_usd REAL, total_debt_usd REAL, equity_usd REAL, diluted_shares REAL,
                buybacks_usd REAL, dividends_paid_usd REAL, acquisitions_usd REAL,
                debt_repayment_usd REAL, debt_issuance_usd REAL, cash_change_usd REAL,
                total_assets_usd REAL, current_assets_usd REAL, current_liabilities_usd REAL,
                accounts_receivable_usd REAL, inventory_usd REAL, cogs_usd REAL, sga_usd REAL,
                ppe_net_usd REAL, goodwill_intangibles_usd REAL,
                total_liabilities_usd REAL, interest_expense_usd REAL, short_term_debt_usd REAL,
                tax_expense_usd REAL, pretax_income_usd REAL, retained_earnings_usd REAL,
                ebit_usd REAL, fact_provenance_json TEXT, updated_at INTEGER NOT NULL,
                first_filed_date TEXT, operating_lease_liability_usd REAL,
                preferred_stock_usd REAL, minority_interest_usd REAL, basic_shares REAL,
                currency TEXT,
                PRIMARY KEY (symbol, period_end, fiscal_period)
            );
            CREATE TABLE sec_acute_events (
                symbol TEXT NOT NULL, accession_no TEXT NOT NULL, event_kind TEXT NOT NULL,
                form TEXT NOT NULL, item_code TEXT, filing_date TEXT NOT NULL,
                acceptance_datetime TEXT, summary_text TEXT, exhibit_99_1_headline TEXT,
                source_url TEXT,
                seller_cik TEXT, seller_name TEXT, seller_relationship TEXT,
                planned_shares REAL, planned_value_usd REAL, approx_sale_date TEXT,
                plan_10b5_1_adoption_date TEXT, is_10b5_1 INTEGER, xml_parsed INTEGER NOT NULL DEFAULT 0,
                obligation_principal_usd REAL, updated_at INTEGER NOT NULL,
                PRIMARY KEY (symbol, accession_no, event_kind)
            );
            INSERT INTO tickers (symbol, name, added_at) VALUES ('MIG9', 'Mig9 Corp', 1);
            INSERT INTO sec_xbrl_quarters (symbol, period_end, fiscal_period, form, revenue_usd, updated_at)
                VALUES ('MIG9', '2025-12-31', 'FY', '10-K', 1000.0, 1);
            INSERT INTO sec_acute_events (symbol, accession_no, event_kind, form, filing_date, updated_at)
                VALUES ('MIG9', '0001-25-000001', 'item_2_03_direct_financial_obligation', '8-K', '2025-12-01', 1);
            PRAGMA user_version = 8;
            ",
        )
        .unwrap();
    }

    let db = Db::open(&db_path).await.unwrap();
    let v: i64 = db
        .with_conn(|c| c.query_row("PRAGMA user_version", [], |r| r.get(0)))
        .await
        .unwrap();
    assert_eq!(v, 11);

    let qs = db.get_sec_xbrl_quarters("MIG9", 10).await.unwrap();
    assert_eq!(qs.len(), 1);
    assert_eq!(qs[0].revenue_usd, Some(1000.0));
    assert_eq!(qs[0].repurchased_shares, None);
    assert_eq!(qs[0].commercial_paper_usd, None);

    let evs = db
        .list_sec_acute_events("MIG9", "2020-01-01", 10)
        .await
        .unwrap();
    assert_eq!(evs.len(), 1);
    assert_eq!(evs[0].details.obligation_distress_indicator, None);

    // Roundtrip non-None values for all three v9 columns.
    let mut q_row = qs[0].clone();
    q_row.repurchased_shares = Some(125_000.0);
    q_row.commercial_paper_usd = Some(45_000_000.0);
    q_row.updated_at = 2;
    db.upsert_sec_xbrl_quarters(&[q_row]).await.unwrap();
    let qs_rt = db.get_sec_xbrl_quarters("MIG9", 10).await.unwrap();
    assert_eq!(qs_rt[0].repurchased_shares, Some(125_000.0));
    assert_eq!(qs_rt[0].commercial_paper_usd, Some(45_000_000.0));

    let mut ev_true = evs[0].clone();
    ev_true.details.obligation_distress_indicator = Some(true);
    ev_true.updated_at = 2;
    let mut ev_false = evs[0].clone();
    ev_false.accession_no = "0001-25-000002".to_string();
    ev_false.details.obligation_distress_indicator = Some(false);
    ev_false.updated_at = 2;
    db.upsert_sec_acute_events(&[ev_true, ev_false])
        .await
        .unwrap();
    let evs_rt = db
        .list_sec_acute_events("MIG9", "2020-01-01", 10)
        .await
        .unwrap();
    assert_eq!(evs_rt.len(), 2);
    assert_eq!(evs_rt[0].details.obligation_distress_indicator, Some(true));
    assert_eq!(evs_rt[1].details.obligation_distress_indicator, Some(false));

    drop(db);
    let _ = std::fs::remove_file(&db_path);
}

#[tokio::test]
async fn stage4_filing_diffs_10k_retention_eps_target_period_deactivate_and_sync_health() {
    let db = common::db().await;
    let now = Utc::now().timestamp();
    db.upsert_cached_ticker(&TickerMetadata {
        symbol: "CPI".into(),
        name: "CPI Card Group".into(),
        cik: Some("0001641614".into()),
        wiki_slug: None,
        added_at: now,
    })
    .await
    .unwrap();

    // 1. Filing text diffs: 10-K (6 sections) + 3x 10-Q (15 sections) + DEF 14A (5 sections) = 26 rows.
    // Even with limit = 16, form-balanced ranking must retain the latest 10-K instead of evicting it.
    let mut diffs = Vec::new();
    for item in [
        "risk_factors",
        "mda",
        "legal_proceedings",
        "controls",
        "critical_estimates",
        "business",
    ] {
        diffs.push(FilingTextDiffRecord {
            symbol: "CPI".into(),
            form: "10-K".into(),
            period_key: "FY2025".into(),
            item_code: item.into(),
            accession_no: "0001641614-26-000001".into(),
            prev_accession: Some("0001641614-25-000001".into()),
            filing_date: "2026-02-20".into(),
            added_paragraphs: 2,
            removed_paragraphs: 1,
            jaccard_churn: Some(0.15),
            risk_keywords: Some("material weakness".into()),
            excerpt: Some("Material weakness disclosed.".into()),
            extraction_confidence: "full".into(),
            provenance_json: "{}".into(),
            updated_at: now,
            ..Default::default()
        });
    }
    for (q_idx, q_date) in [
        (1, "2026-05-10"),
        (2, "2026-08-10"),
        (3, "2026-11-10"),
    ] {
        for item in ["risk_factors", "mda", "legal_proceedings", "controls", "other"] {
            diffs.push(FilingTextDiffRecord {
                symbol: "CPI".into(),
                form: "10-Q".into(),
                period_key: q_date.into(),
                item_code: item.into(),
                accession_no: format!("0001641614-26-00001{q_idx}"),
                prev_accession: Some(format!("0001641614-25-00001{q_idx}")),
                filing_date: q_date.into(),
                added_paragraphs: 1,
                removed_paragraphs: 0,
                jaccard_churn: Some(0.05),
                extraction_confidence: "full".into(),
                provenance_json: "{}".into(),
                updated_at: now,
                ..Default::default()
            });
        }
    }
    for item in ["exec_comp", "auditor", "governance", "related_party", "shareholder"] {
        diffs.push(FilingTextDiffRecord {
            symbol: "CPI".into(),
            form: "DEF 14A".into(),
            period_key: "2026-04-15".into(),
            item_code: item.into(),
            accession_no: "0001641614-26-000005".into(),
            prev_accession: Some("0001641614-25-000005".into()),
            filing_date: "2026-04-15".into(),
            added_paragraphs: 1,
            removed_paragraphs: 0,
            jaccard_churn: Some(0.04),
            extraction_confidence: "full".into(),
            provenance_json: "{}".into(),
            updated_at: now,
            ..Default::default()
        });
    }
    db.upsert_filing_text_diffs(&diffs).await.unwrap();
    let listed_16 = db.list_filing_text_diffs("CPI", 16).await.unwrap();
    assert!(
        listed_16.iter().any(|r| r.form == "10-K"),
        "form-balanced diff query must retain latest 10-K even at limit=16"
    );
    let listed_32 = db.list_filing_text_diffs("CPI", 32).await.unwrap();
    assert_eq!(
        listed_32.iter().filter(|r| r.form == "10-K").count(),
        6,
        "all 6 latest 10-K sections must be returned at limit=32"
    );

    // 2. EPS target_period fallback must pick nearest upcoming quarter (2027Q1 < 2027Q2).
    db.upsert_eps_estimate_snapshots(&[
        EpsEstimateSnapshotRecord {
            symbol: "CPI".into(),
            target_period: "2027Q1".into(),
            captured_date: "2026-12-10".into(),
            eps_estimate: 1.25,
            revenue_est: None,
        },
        EpsEstimateSnapshotRecord {
            symbol: "CPI".into(),
            target_period: "2027Q2".into(),
            captured_date: "2026-12-10".into(),
            eps_estimate: 1.40,
            revenue_est: None,
        },
    ])
    .await
    .unwrap();

    // 3. deactivate_event_link must return the deactivated record with active == false.
    let link = db
        .upsert_event_link(
            "CPI",
            "polymarket",
            "pm-cpi-1",
            "Will CPI Card grow?",
            "bullish",
            None,
        )
        .await
        .unwrap();
    assert!(link.active);
    let deactivated = db
        .deactivate_event_link("CPI", "pm-cpi-1")
        .await
        .unwrap()
        .expect("deactivated link returned");
    assert!(!deactivated.active);

    // 4. sync_health: newer ticker success overrides older __MARKET__ failure, and __MACRO__:CPI
    //    never collides with ticker symbol CPI.
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO source_sync_health (scope, source_name, last_good_sync_utc, last_failure_utc, failure_kind, failure_detail)
             VALUES ('__MARKET__', 'finra', NULL, '2026-12-10T10:00:00Z', 'timeout', 'market fail')",
            [],
        )?;
        conn.execute(
            "INSERT INTO source_sync_health (scope, source_name, last_good_sync_utc, last_failure_utc, failure_kind, failure_detail)
             VALUES ('CPI', 'finra', '2026-12-10T11:00:00Z', NULL, NULL, NULL)",
            [],
        )?;
        conn.execute(
            "INSERT INTO source_sync_health (scope, source_name, last_good_sync_utc, last_failure_utc, failure_kind, failure_detail)
             VALUES ('__MACRO__:CPI', 'fred', NULL, '2026-12-10T11:00:00Z', 'timeout', 'macro cpi fail')",
            [],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    let svc = common::svc_with_config(AppConfig::default(), db.clone());
    let dossier = svc
        .read_cached_ticker_dossier("CPI")
        .await
        .unwrap()
        .unwrap()
        .dossier;
    assert_eq!(
        dossier.market_context.eps_revisions.target_period.as_deref(),
        Some("2027Q1"),
        "EPS target_period fallback must pick nearest upcoming quarter 2027Q1"
    );
    assert!(
        dossier.degraded_sources.is_empty(),
        "newer ticker success and __MACRO__:CPI scope must not degrade CPI dossier: {:?}",
        dossier.degraded_sources
    );
}

#[tokio::test]
async fn v9_to_v10_migration_rebuilds_sec_xbrl_quarters_bitemporal_pk() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let db_path = std::env::temp_dir().join(format!("cvc_v9_to_v10_{nanos}.sqlite"));
    let _ = std::fs::remove_file(&db_path);

    // Seed a genuine v9 DB using migrations 0001..0009.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        for sql in [
            include_str!("../migrations/0001_initial.sql"),
            include_str!("../migrations/0002_high_precision_monitor.sql"),
            include_str!("../migrations/0003_filing_diff_index.sql"),
            include_str!("../migrations/0004_watchlist_separation.sql"),
            include_str!("../migrations/0005_audit_repairs.sql"),
            include_str!("../migrations/0006_daily_prices.sql"),
            include_str!("../migrations/0007_pit_valuation_inputs.sql"),
            include_str!("../migrations/0008_item_203_obligation_principal.sql"),
            include_str!("../migrations/0009_accounting_pit_integrity.sql"),
        ] {
            conn.execute_batch(sql).unwrap();
        }
        let ver: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(ver, 9);

        conn.execute(
            "INSERT INTO tickers (symbol, name, cik, added_at) VALUES ('BITEMP', 'Bitemporal Corp', '0000123456', 1)",
            [],
        )
        .unwrap();
        // Exercise all 3 effective_filed_date backfill branches:
        // 1) first_filed_date present, 2) only filed_date present, 3) neither present -> period_end.
        conn.execute(
            "INSERT INTO sec_xbrl_quarters (symbol, period_end, fiscal_period, form, net_income_usd, filed_date, first_filed_date, updated_at)
             VALUES
             ('BITEMP', '2022-12-31', 'FY', '10-K', 100000000.0, '2024-02-15', '2023-02-15', 1),
             ('BITEMP', '2023-12-31', 'FY', '10-K', 120000000.0, '2024-02-20', NULL, 1),
             ('BITEMP', '2024-12-31', 'FY', '10-K', 140000000.0, NULL, NULL, 1)",
            [],
        )
        .unwrap();
    }

    let db = Db::open(&db_path).await.unwrap();
    let (ver, is_strict): (i64, bool) = db
        .with_conn(|c| {
            let v: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0))?;
            let sql: String = c.query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'sec_xbrl_quarters'",
                [],
                |r| r.get(0),
            )?;
            Ok((v, sql.trim_end().ends_with(") STRICT")))
        })
        .await
        .unwrap();
    assert_eq!(ver, 11);
    assert!(is_strict, "rebuilt sec_xbrl_quarters must remain STRICT");

    let rows = db.get_sec_xbrl_quarters("BITEMP", 10).await.unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].period_end, "2024-12-31");
    assert_eq!(rows[0].effective_filed_date, "2024-12-31");
    assert_eq!(rows[1].period_end, "2023-12-31");
    assert_eq!(rows[1].effective_filed_date, "2024-02-20");
    assert_eq!(rows[2].period_end, "2022-12-31");
    assert_eq!(rows[2].effective_filed_date, "2023-02-15");

    // Upsert a second bitemporal version (10-K/A restatement) for FY2022 and verify coexistence + DESC order.
    let mut restated = rows[2].clone();
    restated.form = "10-K/A".to_string();
    restated.filed_date = Some("2025-02-15".to_string());
    restated.effective_filed_date = "2025-02-15".to_string();
    restated.net_income_usd = Some(50_000_000.0);
    restated.real_estate_gain_on_sale_usd = Some(12_500_000.0);
    restated.updated_at = 2;
    db.upsert_sec_xbrl_quarters(&[restated]).await.unwrap();

    let after = db.get_sec_xbrl_quarters("BITEMP", 10).await.unwrap();
    let fy22: Vec<_> = after
        .iter()
        .filter(|r| r.period_end == "2022-12-31")
        .collect();
    assert_eq!(fy22.len(), 2);
    assert_eq!(fy22[0].effective_filed_date, "2025-02-15");
    assert_eq!(fy22[0].net_income_usd, Some(50_000_000.0));
    assert_eq!(fy22[0].real_estate_gain_on_sale_usd, Some(12_500_000.0));
    assert_eq!(fy22[1].effective_filed_date, "2023-02-15");
    assert_eq!(fy22[1].net_income_usd, Some(100_000_000.0));

    drop(db);
    let _ = std::fs::remove_file(&db_path);
}

#[tokio::test]
async fn issuer_class_reads_legacy_labels_safely_and_rejects_invalid_writes() {
    use crowd_vs_cash::stats::IssuerClass;

    let db = Db::open_in_memory().await.unwrap();
    db.upsert_cached_ticker(&TickerMetadata {
        symbol: "LEGACY".into(),
        name: "Legacy Co.".into(),
        cik: None,
        wiki_slug: None,
        added_at: 0,
    })
    .await
    .unwrap();
    db.set_issuer_class("LEGACY", Some("reit")).await.unwrap();

    let err = db
        .set_issuer_class("LEGACY", Some("not_a_class"))
        .await
        .unwrap_err();
    assert!(matches!(err, crowd_vs_cash::error::CvcError::InvalidArg(_)));
    let kept = db
        .with_conn(|c| {
            c.query_row(
                "SELECT issuer_class FROM tickers WHERE symbol = 'LEGACY'",
                [],
                |r| r.get::<_, Option<IssuerClass>>(0),
            )
        })
        .await
        .unwrap();
    assert_eq!(kept, Some(IssuerClass::Reit));

    db.with_conn(|c| {
        c.execute(
            "UPDATE tickers SET issuer_class = 'legacy_bad' WHERE symbol = 'LEGACY'",
            [],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    let fallback = db
        .with_conn(|c| {
            c.query_row(
                "SELECT issuer_class FROM tickers WHERE symbol = 'LEGACY'",
                [],
                |r| r.get::<_, Option<IssuerClass>>(0),
            )
        })
        .await
        .unwrap();
    assert_eq!(fallback, Some(IssuerClass::GeneralCorporate));
}

#[tokio::test]
async fn sec_acute_events_persists_items_103_105_206_after_migration_0011() {
    use crowd_vs_cash::db::repo::{SecAcuteEventKind, SecAcuteEventRecord, TickerMetadata};

    let db = Db::open_in_memory().await.unwrap();
    let (is_strict, has_idx): (bool, bool) = db
        .with_conn(|c| {
            let sql: String = c.query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'sec_acute_events'",
                [],
                |r| r.get(0),
            )?;
            let idx_count: i64 = c.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_sec_acute_events_symbol_date'",
                [],
                |r| r.get(0),
            )?;
            Ok((sql.trim_end().ends_with(") STRICT"), idx_count == 1))
        })
        .await
        .unwrap();
    assert!(is_strict, "rebuilt sec_acute_events must remain STRICT");
    assert!(
        has_idx,
        "idx_sec_acute_events_symbol_date must be recreated by migration 0011"
    );

    db.upsert_cached_ticker(&TickerMetadata {
        symbol: "MIG11".into(),
        name: "Mig11 Corp".into(),
        cik: Some("0000123456".into()),
        wiki_slug: None,
        added_at: 1,
    })
    .await
    .unwrap();

    let rows = vec![
        SecAcuteEventRecord {
            symbol: "MIG11".into(),
            accession_no: "0001-26-000103".into(),
            event_kind: SecAcuteEventKind::Item103BankruptcyReceivership,
            form: "8-K".into(),
            item_code: Some("1.03".into()),
            filing_date: "2026-12-03".into(),
            updated_at: 1,
            ..Default::default()
        },
        SecAcuteEventRecord {
            symbol: "MIG11".into(),
            accession_no: "0001-26-000105".into(),
            event_kind: SecAcuteEventKind::Item105CybersecurityIncident,
            form: "8-K".into(),
            item_code: Some("1.05".into()),
            filing_date: "2026-12-02".into(),
            updated_at: 1,
            ..Default::default()
        },
        SecAcuteEventRecord {
            symbol: "MIG11".into(),
            accession_no: "0001-26-000206".into(),
            event_kind: SecAcuteEventKind::Item206MaterialImpairments,
            form: "8-K".into(),
            item_code: Some("2.06".into()),
            filing_date: "2026-12-01".into(),
            updated_at: 1,
            ..Default::default()
        },
    ];
    db.upsert_sec_acute_events(&rows).await.unwrap();
    let got = db
        .list_sec_acute_events("MIG11", "2026-01-01", 10)
        .await
        .unwrap();
    assert_eq!(got.len(), 3);
    assert_eq!(
        got[0].event_kind,
        SecAcuteEventKind::Item103BankruptcyReceivership
    );
    assert_eq!(
        got[1].event_kind,
        SecAcuteEventKind::Item105CybersecurityIncident
    );
    assert_eq!(
        got[2].event_kind,
        SecAcuteEventKind::Item206MaterialImpairments
    );
}

#[tokio::test]
async fn degraded_sources_global_rank_clears_stale_scope_and_retail_chatter_skips_freshness() {
    let db = Db::open_in_memory().await.unwrap();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO source_sync_health (scope, source_name, last_good_sync_utc, last_failure_utc, failure_kind, failure_detail)
             VALUES ('OLD', 'finra', NULL, '2026-12-01T00:00:00Z', 'network_error', 'timeout')",
            [],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    let svc = common::svc_with_config(AppConfig::default(), db.clone());
    assert_eq!(
        svc.sync_and_status(None, true)
            .await
            .unwrap()
            .degraded_sources
            .len(),
        1
    );
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO source_sync_health (scope, source_name, last_good_sync_utc, last_failure_utc, failure_kind, failure_detail)
             VALUES ('NEW', 'finra', '2026-12-05T00:00:00Z', NULL, NULL, NULL)",
            [],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    assert!(
        svc.sync_and_status(None, true)
            .await
            .unwrap()
            .degraded_sources
            .is_empty(),
        "newer successful scope must clear older degraded row for the same source"
    );

    let now_ts = Utc::now().timestamp();
    let stale_ts = now_ts - 5 * 86_400;
    db.upsert_cached_ticker(&TickerMetadata {
        symbol: "STALE".into(),
        name: "Stale Corp".into(),
        cik: None,
        wiki_slug: None,
        added_at: stale_ts,
    })
    .await
    .unwrap();
    db.upsert_market_quote(&crowd_vs_cash::db::repo::MarketQuoteRecord {
        symbol: "STALE".into(),
        source: "finnhub".into(),
        price: 10.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(stale_ts),
        updated_at: stale_ts,
    })
    .await
    .unwrap();
    db.upsert_retail_chatter_daily(&[crowd_vs_cash::db::repo::RetailChatterRecord {
        symbol: "STALE".into(),
        trade_date: Utc::now().format("%Y-%m-%d").to_string(),
        source: "apewisdom".into(),
        rank: Some(10),
        rank_24h_ago: None,
        mentions_24h: Some(5),
        mentions_24h_ago: None,
        upvotes_24h: None,
        updated_at: now_ts,
    }])
    .await
    .unwrap();
    let fresh = svc.ticker_cache_freshness("STALE").await.unwrap();
    assert!(fresh.is_stale, "global retail chatter must not mark STALE fresh");
}
