use crowd_vs_cash::db::Db;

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
