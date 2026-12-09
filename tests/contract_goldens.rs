#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use chrono::{Duration, Utc};
use crowd_vs_cash::config::AppConfig;
use crowd_vs_cash::db::repo::{
    AnalystRecommendationRecord, CompanyValuationRecord, EarningsRecord, EpsEstimateSnapshotRecord,
    FilingTextDiffRecord, InsiderSyncMetaRecord, InsiderTxRecord, MacroSeriesObservationRecord,
    MarketQuoteRecord, RetailChatterRecord, SecXbrlQuarterRecord, TextEvidenceRecord, TickerRecord,
    WikiSpikeAuditRecord,
};
use crowd_vs_cash::service::{
    DossierCompleteness, FundamentalContext, MacroDataCompleteness, TickerDossier, WatchlistScanRow,
};
use crowd_vs_cash::sources::edgar::parse_xbrl_company_facts_json;
use crowd_vs_cash::stats::{
    ForensicsInput, ForensicsStats, IssuerClass, MacroDiagnostics, SnapshotDiffReport,
    compute_forensics,
};
use serde_json::Value;

mod common;

fn hash_json(val: &Value) -> String {
    let bytes = serde_json::to_vec(val).unwrap();
    blake3::hash(&bytes).to_hex().to_string()
}

fn normalize_dynamic_fields(val: &mut Value, today_str: &str) {
    match val {
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                match k.as_str() {
                    "as_of_utc" | "captured_at" => *v = Value::String("<TS>".to_string()),
                    "updated_at" => *v = Value::Number(0.into()),
                    "snapshot_date" | "current_snapshot_date" => {
                        if v.as_str() == Some(today_str) {
                            *v = Value::String("<TODAY>".to_string());
                        }
                    }
                    "sources" => {
                        if let Value::Array(arr) = v {
                            arr.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
                        }
                    }
                    _ => normalize_dynamic_fields(v, today_str),
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                normalize_dynamic_fields(item, today_str);
            }
        }
        _ => {}
    }
}

fn canonicalize_xbrl_records(records: &mut [SecXbrlQuarterRecord]) {
    for rec in records.iter_mut() {
        rec.updated_at = 0;
        if let Some(raw) = rec.fact_provenance_json.take() {
            let val: Value = serde_json::from_str(&raw).unwrap();
            rec.fact_provenance_json = Some(serde_json::to_string(&val).unwrap());
        }
    }
    records.sort_by(|a, b| {
        b.period_end
            .cmp(&a.period_end)
            .then_with(|| a.fiscal_period.cmp(&b.fiscal_period))
    });
}

fn check_or_print(name: &str, actual: &str, expected: &str) {
    if std::env::var("PRINT_GOLDENS").is_ok() {
        println!("GOLDEN {name} = \"{actual}\";");
    } else {
        assert_eq!(actual, expected, "golden mismatch for {name}");
    }
}

#[test]
fn xbrl_fixtures_and_schemas_match_baseline_goldens() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let fixtures = [
        ("bank", IssuerClass::BankOrInsurer, ""),
        ("industrial", IssuerClass::GeneralCorporate, ""),
        ("reit", IssuerClass::Reit, ""),
        ("retailer_leases", IssuerClass::GeneralCorporate, ""),
        ("saas_high_sbc", IssuerClass::GeneralCorporate, ""),
    ];

    let mut xbrl_hashes = Vec::new();
    for (name, issuer_class, _) in fixtures {
        let path = manifest_dir
            .join("tests/fixtures/xbrl")
            .join(name)
            .join("companyfacts.json");
        let raw = std::fs::read_to_string(path).unwrap();
        let mut records = parse_xbrl_company_facts_json(&raw, name).unwrap();
        canonicalize_xbrl_records(&mut records);
        let rec_hash = hash_json(&serde_json::to_value(&records).unwrap());
        let forensics = compute_forensics(ForensicsInput {
            rows: &records,
            issuer: issuer_class,
            cik: Some("0000123456"),
        });
        let for_hash = hash_json(&serde_json::to_value(&forensics).unwrap());
        xbrl_hashes.push((name, rec_hash, for_hash));
    }

    let expected_xbrl = [
        (
            "bank",
            "33bf33905592fd28d48d1bf19df7dc32ca73a5976384dce1b87ea971086f6a92",
            "58269742e45f821494549fbe5d7c3d16d6e6b980f97daa27da9055a5d86144d5",
        ),
        (
            "industrial",
            "7dd56c5a000b41c5f35e583d7d9605cb672e9b0d67f4282c64151ece0141daa7",
            "25fb8370b93b31f0931f4be74ddebcae307746c0d29de3be556691abadb8b119",
        ),
        (
            "reit",
            "2c4699e062ffed3a41d378efa5a5d59d30bae7f3aad391f6410196f07b7ad613",
            "36f98b0b08cfe6b620cfc76eef4ad514292e5790042f9a32eb029ddbc9766405",
        ),
        (
            "retailer_leases",
            "4efd575afa298ba9e5c01973346c5aeb15ed1af384e0e85d2e2b72f8e6a308c3",
            "8d5974cde86c8d9784d1b0430f04bafa0915164bada7db7aeb50316b563158db",
        ),
        (
            "saas_high_sbc",
            "9ced071b3a919db61abf80e8f0ae4f62a2109dc8c82d7f74528d103d0d0de7ef",
            "b1e4944ba7ef60f2f05bd4d58355534953d60d5f423c22a1139519822c4c2c29",
        ),
    ];
    for ((name, rec_h, for_h), (_, exp_rec, exp_for)) in
        xbrl_hashes.iter().zip(expected_xbrl.iter())
    {
        check_or_print(&format!("xbrl_{name}_records"), rec_h, exp_rec);
        check_or_print(&format!("xbrl_{name}_forensics"), for_h, exp_for);
    }

    let schemas = [
        (
            "schema_TickerDossier",
            hash_json(&serde_json::to_value(schemars::schema_for!(TickerDossier)).unwrap()),
            "346e97e4b50439f29f81c0801e532e3584b0142dcc6fbd351c0a27a81f4ca989",
        ),
        (
            "schema_FundamentalContext",
            hash_json(&serde_json::to_value(schemars::schema_for!(FundamentalContext)).unwrap()),
            "d3c9a888169fc88eb3d85da38db2dc0e3aa270dcedd263d8e7a71f594894bdf9",
        ),
        (
            "schema_WatchlistScanRow",
            hash_json(&serde_json::to_value(schemars::schema_for!(WatchlistScanRow)).unwrap()),
            "e168fe0c8c554c3423ebc3dcf0497871a931c6157dc651de88d8f585d4cbf953",
        ),
        (
            "schema_SnapshotDiffReport",
            hash_json(&serde_json::to_value(schemars::schema_for!(SnapshotDiffReport)).unwrap()),
            "d57f46612e721a8525873cfef313e16d5e2609d4fddac12ee8757d841ce450eb",
        ),
        (
            "schema_DossierCompleteness",
            hash_json(&serde_json::to_value(schemars::schema_for!(DossierCompleteness)).unwrap()),
            "0a878cba7d49b889f4730472bc578a4fe10ad1aeb10ed52d288b5d6bba4d59ca",
        ),
        (
            "schema_MacroDataCompleteness",
            hash_json(&serde_json::to_value(schemars::schema_for!(MacroDataCompleteness)).unwrap()),
            "32bd3fe09baf77dd477d151c815aca4872155c4b640d874cb5eb7b3b5e0c10b4",
        ),
        (
            "schema_MacroDiagnostics",
            hash_json(&serde_json::to_value(schemars::schema_for!(MacroDiagnostics)).unwrap()),
            "6bb68b9718c4f06fda5d3d3a1d0a0a9f4f5a0ad89643a84e49e15c2251af3528",
        ),
        (
            "schema_ForensicsStats",
            hash_json(&serde_json::to_value(schemars::schema_for!(ForensicsStats)).unwrap()),
            "9f347510f41dc82c29a88e2424df48ab182bc32e1b87b11aa0186bc9deabc42b",
        ),
    ];
    for (name, actual, exp) in schemas {
        check_or_print(name, &actual, exp);
    }
}

#[tokio::test]
async fn cached_service_json_outputs_match_baseline_goldens() {
    let db = common::db().await;
    let config = AppConfig {
        finnhub_api_key: Some("test-fh".to_string()),
        fred_api_key: Some("test-fred".to_string()),
        ..AppConfig::default()
    };
    let svc = common::svc_with_config(config, db.clone());

    let now = Utc::now();
    let today = now.date_naive();
    let today_str = today.format("%Y-%m-%d").to_string();
    let fixed_ts = today.and_hms_opt(12, 0, 0).unwrap().and_utc().timestamp();
    let now_ts = now.timestamp();

    let acme = TickerRecord {
        symbol: "ACME".into(),
        name: "Acme Corp".into(),
        cik: Some("0000123456".into()),
        wiki_slug: Some("Acme_Corp".into()),
        added_at: fixed_ts,
    };
    db.upsert_ticker(&acme).await.unwrap();
    db.set_issuer_class("ACME", Some("general_corporate"))
        .await
        .unwrap();

    let wiki: Vec<(String, i64)> = (0..40)
        .map(|i| {
            let d = (today - Duration::days(40 - i))
                .format("%Y-%m-%d")
                .to_string();
            (d, if i >= 37 { 9_000 } else { 1_000 })
        })
        .collect();
    db.upsert_wiki_views("ACME", &wiki).await.unwrap();
    db.upsert_wiki_spike_audit(&WikiSpikeAuditRecord {
        symbol: "ACME".into(),
        slug: "Acme_Corp".into(),
        is_obituary_or_bio: false,
        is_non_company_page: false,
        has_cultural_edits: false,
        has_financial_edits: true,
        edits_7d: 5,
        detail: Some("Earnings revision edits".into()),
        updated_at: now_ts,
    })
    .await
    .unwrap();

    let mut finra = Vec::new();
    for i in 0..30 {
        let d = (today - Duration::days(30 - i))
            .format("%Y-%m-%d")
            .to_string();
        let ratio = if i >= 25 { 0.68 } else { 0.41 };
        finra.push(("ACME".into(), d, ratio * 1000.0, 1000.0, ratio));
    }
    db.upsert_finra_short_rows(&finra).await.unwrap();

    let trade_date = (today - Duration::days(4)).format("%Y-%m-%d").to_string();
    db.replace_insider_transactions_for_symbol(
        "ACME",
        &(today - Duration::days(90)).format("%Y-%m-%d").to_string(),
        &[InsiderTxRecord {
            accession_no: "0001-26-000001".into(),
            line_idx: 0,
            symbol: "ACME".into(),
            filing_date: trade_date.clone(),
            trade_date: trade_date.clone(),
            insider_name: "JANE DOE".into(),
            insider_title: "Chief Executive Officer".into(),
            tx_code: "P".into(),
            shares: 4_000.0,
            price: 100.0,
            usd_value: 400_000.0,
            is_10b5_1: false,
            is_corporate_insider: true,
            is_ten_pct_owner: false,
            ownership_type: "D".into(),
            nature_of_ownership: None,
            post_tx_shares: Some(40_000.0),
            rpt_owner_cik: Some("000999".into()),
            is_amendment: false,
            pre_tx_shares: Some(36_000.0),
            is_plan_flagged: false,
            is_footnote_10b5_1: false,
            is_tax_withholding: false,
        }],
    )
    .await
    .unwrap();
    db.upsert_insider_sync_meta(&InsiderSyncMetaRecord {
        symbol: "ACME".into(),
        skipped_non_issuer_filings: 0,
        truncated_by_fetch_cap: false,
        updated_at: now_ts,
    })
    .await
    .unwrap();

    db.upsert_market_quote(&MarketQuoteRecord {
        symbol: "ACME".into(),
        source: "finnhub".into(),
        price: 105.0,
        change: Some(4.0),
        change_pct: Some(3.96),
        high: Some(106.0),
        low: Some(100.0),
        open: Some(101.0),
        prev_close: Some(101.0),
        quote_ts: Some(fixed_ts),
        updated_at: fixed_ts,
    })
    .await
    .unwrap();

    db.upsert_company_valuation(&CompanyValuationRecord {
        symbol: "ACME".into(),
        source: "finnhub".into(),
        currency: Some("USD".into()),
        finnhub_industry: Some("Machinery".into()),
        market_cap_usd: Some(10_500_000_000.0),
        shares_outstanding: Some(100_000_000.0),
        pe_ttm: Some(22.5),
        forward_pe: Some(19.0),
        pb_annual: Some(4.2),
        equity_p_fcf_ttm: Some(25.0),
        ev_to_ebitda_ttm: Some(14.5),
        operating_margin_ttm_pct: Some(20.0),
        week_52_high: Some(120.0),
        week_52_low: Some(80.0),
        series_json: Some(r#"{"pe":[["2022-12-31",18.0],["2023-12-31",20.0],["2024-12-31",21.0],["2025-12-31",25.0]],"pb":[],"ev_ebitda":[]}"#.to_string()),
        updated_at: now_ts,
    })
    .await
    .unwrap();

    let xbrl_row = |period_end: &str, ocf: f64, capex: f64, ni: f64| SecXbrlQuarterRecord {
        symbol: "ACME".into(),
        period_end: period_end.into(),
        fiscal_period: "FY".into(),
        form: "10-K".into(),
        revenue_usd: Some(1_000_000_000.0),
        eps_diluted: Some(1.1),
        operating_income_usd: Some(200_000_000.0),
        da_usd: Some(80_000_000.0),
        net_income_usd: Some(ni),
        ocf_usd: Some(ocf),
        capex_usd: Some(capex),
        buybacks_usd: Some(50_000_000.0),
        cash_st_inv_usd: Some(300_000_000.0),
        total_debt_usd: Some(400_000_000.0),
        equity_usd: Some(900_000_000.0),
        diluted_shares: Some(100_000_000.0),
        total_assets_usd: Some(2_000_000_000.0),
        current_assets_usd: Some(800_000_000.0),
        current_liabilities_usd: Some(400_000_000.0),
        accounts_receivable_usd: Some(150_000_000.0),
        inventory_usd: Some(120_000_000.0),
        ppe_net_usd: Some(500_000_000.0),
        goodwill_intangibles_usd: Some(200_000_000.0),
        operating_lease_liability_usd: None,
        sbc_usd: Some(40_000_000.0),
        interest_expense_usd: Some(20_000_000.0),
        cogs_usd: Some(500_000_000.0),
        sga_usd: Some(300_000_000.0),
        total_liabilities_usd: Some(1_100_000_000.0),
        dividends_paid_usd: Some(10_000_000.0),
        acquisitions_usd: None,
        debt_repayment_usd: Some(20_000_000.0),
        debt_issuance_usd: None,
        cash_change_usd: None,
        preferred_stock_usd: None,
        minority_interest_usd: None,
        accession_no: Some("0000123456-25-000001".into()),
        fact_provenance_json: None,
        currency: Some("USD".into()),
        filed_date: Some("2025-02-15".into()),
        updated_at: now_ts,
    };
    db.upsert_sec_xbrl_quarters(&[
        xbrl_row("2023-12-31", 200_000_000.0, 50_000_000.0, 90_000_000.0),
        xbrl_row("2024-12-31", 220_000_000.0, 55_000_000.0, 100_000_000.0),
        xbrl_row("2025-12-31", 250_000_000.0, 60_000_000.0, 110_000_000.0),
    ])
    .await
    .unwrap();

    db.upsert_analyst_recommendations(&[AnalystRecommendationRecord {
        symbol: "ACME".into(),
        period: "2026-11-01".into(),
        strong_buy: 4,
        buy: 4,
        hold: 2,
        sell: 0,
        strong_sell: 0,
        updated_at: now_ts,
    }])
    .await
    .unwrap();

    db.upsert_earnings_records(&[EarningsRecord {
        symbol: "ACME".into(),
        period: "2026-09-30".into(),
        record_type: "surprise".into(),
        quarter: Some(3),
        year: Some(2026),
        actual_eps: Some(1.15),
        estimate_eps: Some(1.05),
        surprise: Some(0.10),
        surprise_pct: Some(9.52),
        revenue_estimate: None,
        revenue_actual: None,
        hour: None,
        updated_at: now_ts,
    }])
    .await
    .unwrap();

    db.upsert_eps_estimate_snapshots(&[
        EpsEstimateSnapshotRecord {
            symbol: "ACME".into(),
            target_period: "2026-12-31".into(),
            captured_date: (today - Duration::days(30)).format("%Y-%m-%d").to_string(),
            eps_estimate: 1.25,
            revenue_est: Some(300_000_000.0),
        },
        EpsEstimateSnapshotRecord {
            symbol: "ACME".into(),
            target_period: "2026-12-31".into(),
            captured_date: today_str.clone(),
            eps_estimate: 1.15,
            revenue_est: Some(295_000_000.0),
        },
    ])
    .await
    .unwrap();

    let chatter: Vec<RetailChatterRecord> = (0..35)
        .map(|i| RetailChatterRecord {
            symbol: "ACME".into(),
            trade_date: (today - Duration::days(35 - i))
                .format("%Y-%m-%d")
                .to_string(),
            source: "apewisdom".into(),
            rank: Some(if i >= 33 { 8 } else { 40 }),
            rank_24h_ago: Some(40),
            mentions_24h: Some(if i >= 33 { 250 } else { 30 }),
            mentions_24h_ago: Some(30),
            upvotes_24h: Some(500),
            updated_at: now_ts,
        })
        .collect();
    db.upsert_retail_chatter_daily(&chatter).await.unwrap();

    db.upsert_text_evidence(&[
        TextEvidenceRecord {
            id: "news1".into(),
            symbol: "ACME".into(),
            source: "google_news".into(),
            published_at: fixed_ts - 3_600,
            title_or_text: "Acme Corp beats Q3 expectations - Reuters".into(),
            url: Some("https://example.com/news1".into()),
        },
        TextEvidenceRecord {
            id: "sec1".into(),
            symbol: "ACME".into(),
            source: "sec_filing".into(),
            published_at: fixed_ts - 7_200,
            title_or_text: "8-K: Item 2.02 Results of Operations".into(),
            url: Some("https://www.sec.gov/Archives/edgar/data/123456/doc.htm".into()),
        },
    ])
    .await
    .unwrap();

    db.upsert_filing_text_diffs(&[FilingTextDiffRecord {
        symbol: "ACME".into(),
        form: "10-K".into(),
        period_key: "FY2025".into(),
        item_code: "risk_factors".into(),
        accession_no: "0000123456-26-000001".into(),
        prev_accession: Some("0000123456-25-000001".into()),
        filing_date: "2026-02-15".into(),
        added_paragraphs: 2,
        removed_paragraphs: 1,
        jaccard_churn: Some(0.18),
        risk_keywords: Some("material weakness".into()),
        excerpt: Some("A risk factor paragraph.".into()),
        extraction_confidence: "full".into(),
        provenance_json: "{}".into(),
        updated_at: now_ts,
    }])
    .await
    .unwrap();

    db.upsert_macro_series_observations(&[
        MacroSeriesObservationRecord {
            series_id: "BAMLH0A0HYM2".into(),
            observation_date: (today - Duration::days(2)).format("%Y-%m-%d").to_string(),
            value: 3.15,
            fetched_at: now_ts,
        },
        MacroSeriesObservationRecord {
            series_id: "BAMLC0A0CM".into(),
            observation_date: (today - Duration::days(2)).format("%Y-%m-%d").to_string(),
            value: 0.92,
            fetched_at: now_ts,
        },
    ])
    .await
    .unwrap();

    // Seed one historical snapshot so get_ticker_diff / get_watchlist_diff have a baseline.
    let prior_date = (today - Duration::days(7)).format("%Y-%m-%d").to_string();
    let dossier_1 = svc
        .build_ticker_dossier(&acme, false, vec![])
        .await
        .unwrap();
    let mut d1_val = serde_json::to_value(&dossier_1).unwrap();
    normalize_dynamic_fields(&mut d1_val, &today_str);
    check_or_print(
        "service_build_ticker_dossier",
        &hash_json(&d1_val),
        "b902f8e26a0e7ebbb48fc85e3d160c4976f694616db32a3bd7e9c55fc27a52d8",
    );

    let forensics_ctx = svc.get_fundamental_forensics("ACME").await.unwrap();
    let mut f_val = serde_json::to_value(&forensics_ctx).unwrap();
    normalize_dynamic_fields(&mut f_val, &today_str);
    check_or_print(
        "service_get_fundamental_forensics",
        &hash_json(&f_val),
        "d994825dcb002b7e2d540da424487a9b128b75739488e079591f80f7fbf6a094",
    );

    let scan = svc.scan_watchlist("flag_count", 25).await.unwrap();
    let mut s_val = serde_json::to_value(&scan).unwrap();
    normalize_dynamic_fields(&mut s_val, &today_str);
    check_or_print(
        "service_scan_watchlist",
        &hash_json(&s_val),
        "5e783c7de19238a11df0cd97964349e611043635d0fb8e8cfa07d7bd1dd3f689",
    );

    // Insert a prior-week snapshot and test diff endpoints.
    let latest_snap = db.get_latest_snapshot("ACME").await.unwrap().unwrap();
    db.upsert_snapshot(&crowd_vs_cash::db::repo::TickerSnapshotRecord {
        snapshot_date: prior_date,
        captured_at: format!(
            "{}T00:00:00Z",
            (today - Duration::days(7)).format("%Y-%m-%d")
        ),
        active_flags_json: "[\"insider_cluster_buy\"]".to_string(),
        ..latest_snap
    })
    .await
    .unwrap();

    let tdiff = svc.get_ticker_diff("ACME", None).await.unwrap();
    let mut td_val = serde_json::to_value(&tdiff).unwrap();
    normalize_dynamic_fields(&mut td_val, &today_str);
    check_or_print(
        "service_get_ticker_diff",
        &hash_json(&td_val),
        "74580d43c1ec0eedf55b053a9922036d31b5a07735f23a6ce5a592d63d2cf23b",
    );

    let wdiff = svc.get_watchlist_diff(None).await.unwrap();
    let mut wd_val = serde_json::to_value(&wdiff).unwrap();
    normalize_dynamic_fields(&mut wd_val, &today_str);
    check_or_print(
        "service_get_watchlist_diff",
        &hash_json(&wd_val),
        "33b30652fea8b7cf97352388fd390648db29b0974b6e8b19864b947fd9c88b16",
    );

    let status = svc.sync_and_status(None, true).await.unwrap();
    let mut st_val = serde_json::to_value(&status).unwrap();
    normalize_dynamic_fields(&mut st_val, &today_str);
    check_or_print(
        "service_sync_and_status_dry_run",
        &hash_json(&st_val),
        "8f609e62a6603bdce4d7c880c1a2680b3f2af5c34a4579332d472b07ce5bca04",
    );
}
