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
            ..Default::default()
        });
        let for_hash = hash_json(&serde_json::to_value(&forensics).unwrap());
        xbrl_hashes.push((name, rec_hash, for_hash));
    }

    let expected_xbrl = [
        (
            "bank",
            "33bf33905592fd28d48d1bf19df7dc32ca73a5976384dce1b87ea971086f6a92",
            "48effe9a355e61f2bd1054011aa7e89963be9c44f7a2e43a46a39083005ab31b",
        ),
        (
            "industrial",
            "7dd56c5a000b41c5f35e583d7d9605cb672e9b0d67f4282c64151ece0141daa7",
            "755492d845edd4062c94c137cca4ae417e91c4da18777eced3b20b15bfedc1d4",
        ),
        (
            "reit",
            "2c4699e062ffed3a41d378efa5a5d59d30bae7f3aad391f6410196f07b7ad613",
            "9c42833a6a87f7a02ba806c20a0394c1bacfb18fd728b99d686a7709047b2eff",
        ),
        (
            "retailer_leases",
            "4efd575afa298ba9e5c01973346c5aeb15ed1af384e0e85d2e2b72f8e6a308c3",
            "882b5e059172e65b191e238e0c128b71996aaa744c4c39a6f1be4de297a9fee0",
        ),
        (
            "saas_high_sbc",
            "9ced071b3a919db61abf80e8f0ae4f62a2109dc8c82d7f74528d103d0d0de7ef",
            "d9a64917766cb5668410a97f3f338f3a7c2b5254b128d4123e746a519f689316",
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
            "7c656807fc78ba3d13493ac42363e335a72a6a8e1e48b2c125a087c552a8fb77",
        ),
        (
            "schema_FundamentalContext",
            hash_json(&serde_json::to_value(schemars::schema_for!(FundamentalContext)).unwrap()),
            "80532c79c611c77839e1c747dbe5aa8e7ae4c82ea629617ca0d1b86f8be5204b",
        ),
        (
            "schema_WatchlistScanRow",
            hash_json(&serde_json::to_value(schemars::schema_for!(WatchlistScanRow)).unwrap()),
            "71dbb7d31e125303f6e509a1e2644f2ce61243c55cc5d0819db58370356d7fb2",
        ),
        (
            "schema_SnapshotDiffReport",
            hash_json(&serde_json::to_value(schemars::schema_for!(SnapshotDiffReport)).unwrap()),
            "b2ec7ea4e818c1cc546caf1e6ea1dbf2ca3b8abbaab57e2d915ab19392c72b96",
        ),
        (
            "schema_DossierCompleteness",
            hash_json(&serde_json::to_value(schemars::schema_for!(DossierCompleteness)).unwrap()),
            "4b17e738723182306ffa4cad89eb57a341598c4770a7ec6435aff7fcc0b304e9",
        ),
        (
            "schema_MacroDataCompleteness",
            hash_json(&serde_json::to_value(schemars::schema_for!(MacroDataCompleteness)).unwrap()),
            "fa0673302f87685b0a539604533c65900c00e745a9ea47b3e3ca059947f351ce",
        ),
        (
            "schema_MacroDiagnostics",
            hash_json(&serde_json::to_value(schemars::schema_for!(MacroDiagnostics)).unwrap()),
            "6bb68b9718c4f06fda5d3d3a1d0a0a9f4f5a0ad89643a84e49e15c2251af3528",
        ),
        (
            "schema_ForensicsStats",
            hash_json(&serde_json::to_value(schemars::schema_for!(ForensicsStats)).unwrap()),
            "67767b897039d118037950d1191d6a416ea90b00a100a054c0f308d00bd81958",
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
            ..Default::default()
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
        short_term_debt_usd: None,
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
        ..Default::default()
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
        "b74eb10778dd761cb3cad5723c2392ee8527ccb50811be74ab2657d8e7fc1e31",
    );

    let forensics_ctx = svc.get_fundamental_forensics("ACME").await.unwrap();
    let mut f_val = serde_json::to_value(&forensics_ctx).unwrap();
    normalize_dynamic_fields(&mut f_val, &today_str);
    check_or_print(
        "service_get_fundamental_forensics",
        &hash_json(&f_val),
        "4ec286151495bee7288a64027a3a679c81dad40741bd5d09f4eb86c9dbeda4f4",
    );

    let scan = svc.scan_watchlist("flag_count", 25).await.unwrap();
    let mut s_val = serde_json::to_value(&scan).unwrap();
    normalize_dynamic_fields(&mut s_val, &today_str);
    check_or_print(
        "service_scan_watchlist",
        &hash_json(&s_val),
        "e1fd81f6da50c0d1a5d0bc26a4c825e255c347e26649cab2fadb6bdfa07bfbf9",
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
        "e02d11b9aaa59a303e61a8ac4f0c85df88e8b49dfe3836586ba3b276fb76a56d",
    );

    let wdiff = svc.get_watchlist_diff(None).await.unwrap();
    let mut wd_val = serde_json::to_value(&wdiff).unwrap();
    normalize_dynamic_fields(&mut wd_val, &today_str);
    check_or_print(
        "service_get_watchlist_diff",
        &hash_json(&wd_val),
        "b590bf1e6a8e288494e8bf071ffd470f9460847d64b7350f445df88cf72da9f7",
    );

    let status = svc.sync_and_status(None, true).await.unwrap();
    let mut st_val = serde_json::to_value(&status).unwrap();
    normalize_dynamic_fields(&mut st_val, &today_str);
    check_or_print(
        "service_sync_and_status_dry_run",
        &hash_json(&st_val),
        "9f8b02650b22a1b322011ac52dbd96fd929cef3fe72788f16a183ddb8343b96e",
    );
}

#[tokio::test]
async fn presentation_parity_cli_publisher_and_mcp_emit_identical_flags() {
    use std::collections::BTreeSet;

    use crowd_vs_cash::cli_output::{
        render_watchlist_briefing_html, render_watchlist_briefing_markdown,
    };

    let db = common::db().await;
    let anchor = crowd_vs_cash::sources::finra::latest_expected_finra_trade_date(Utc::now());
    for offset in 0..95_i64 {
        let day = anchor - Duration::days(offset);
        let cache_key = format!("finra:cnms:{}", day.format("%Y%m%d"));
        db.cache_put(&cache_key, "__HOLIDAY__", 3600).await.unwrap();
    }
    let now_ts = Utc::now().timestamp();
    let ticker = TickerRecord {
        symbol: "PRTY".into(),
        name: "Parity Corp".into(),
        cik: Some("0000999999".into()),
        wiki_slug: Some("Parity_Corp".into()),
        added_at: now_ts,
    };
    db.upsert_ticker(&ticker).await.unwrap();

    // Seed XBRL quarters that trigger sloan_accruals_high, buyback_mirage, and refinancing_cliff.
    let mut quarters: Vec<SecXbrlQuarterRecord> = [
        ("2024-12-31", 100.0e6),
        ("2025-03-31", 100.0e6),
        ("2025-06-30", 100.0e6),
        ("2025-09-30", 100.0e6),
        ("2025-12-31", 105.0e6),
    ]
    .into_iter()
    .map(|(end, shares)| SecXbrlQuarterRecord {
        symbol: "PRTY".into(),
        period_end: end.into(),
        fiscal_period: "Q".into(),
        form: "10-Q".into(),
        revenue_usd: Some(500_000_000.0),
        eps_diluted: Some(0.5),
        operating_income_usd: Some(13_000_000.0),
        da_usd: Some(5_000_000.0),
        net_income_usd: Some(80_000_000.0),
        ocf_usd: Some(10_000_000.0),
        capex_usd: Some(2_000_000.0),
        buybacks_usd: Some(25_000_000.0),
        cash_st_inv_usd: Some(50_000_000.0),
        total_debt_usd: Some(1_000_000_000.0),
        equity_usd: Some(300_000_000.0),
        diluted_shares: Some(shares),
        total_assets_usd: Some(1_500_000_000.0),
        current_assets_usd: Some(400_000_000.0),
        current_liabilities_usd: Some(200_000_000.0),
        accounts_receivable_usd: None,
        inventory_usd: None,
        ppe_net_usd: None,
        goodwill_intangibles_usd: None,
        operating_lease_liability_usd: None,
        short_term_debt_usd: Some(600_000_000.0),
        sbc_usd: Some(25_000_000.0),
        interest_expense_usd: Some(5_000_000.0),
        cogs_usd: None,
        sga_usd: None,
        total_liabilities_usd: Some(1_200_000_000.0),
        dividends_paid_usd: None,
        acquisitions_usd: None,
        debt_repayment_usd: None,
        debt_issuance_usd: None,
        cash_change_usd: None,
        preferred_stock_usd: None,
        minority_interest_usd: None,
        accession_no: Some("0000999999-26-000001".into()),
        fact_provenance_json: None,
        currency: Some("USD".into()),
        filed_date: Some("2026-02-15".into()),
        updated_at: now_ts,
    })
    .collect();
    // Add FY rows without mutating quarterly Vec
    let q_template = quarters.pop().unwrap();
    quarters.push(q_template.clone());
    db.upsert_sec_xbrl_quarters(&quarters).await.unwrap();
    db.upsert_sec_xbrl_quarters(&[
        SecXbrlQuarterRecord {
            symbol: "PRTY".into(),
            period_end: "2024-12-31".into(),
            fiscal_period: "FY".into(),
            form: "10-K".into(),
            revenue_usd: Some(1_800_000_000.0),
            net_income_usd: Some(100_000_000.0),
            ocf_usd: Some(50_000_000.0),
            total_assets_usd: Some(1_200_000_000.0),
            diluted_shares: Some(100_000_000.0),
            ..q_template.clone()
        },
        SecXbrlQuarterRecord {
            symbol: "PRTY".into(),
            period_end: "2025-12-31".into(),
            fiscal_period: "FY".into(),
            form: "10-K".into(),
            revenue_usd: Some(2_000_000_000.0),
            net_income_usd: Some(320_000_000.0),
            ocf_usd: Some(40_000_000.0),
            capex_usd: Some(8_000_000.0),
            buybacks_usd: Some(100_000_000.0),
            sbc_usd: Some(100_000_000.0),
            total_assets_usd: Some(1_500_000_000.0),
            diluted_shares: Some(105_000_000.0),
            ..q_template
        },
    ])
    .await
    .unwrap();
    db.upsert_filing_text_diffs(&[FilingTextDiffRecord {
        symbol: "PRTY".into(),
        form: "10-K".into(),
        period_key: "FY2025".into(),
        item_code: "risk_factors".into(),
        accession_no: "0000999999-26-000001".into(),
        prev_accession: Some("0000999999-25-000001".into()),
        filing_date: "2026-02-15".into(),
        added_paragraphs: 1,
        removed_paragraphs: 1,
        jaccard_churn: Some(0.25),
        risk_keywords: Some("refinancing".into()),
        excerpt: Some("Debt maturities require near-term refinancing.".into()),
        extraction_confidence: "full".into(),
        provenance_json: serde_json::json!({
            "redline_tokens": [
                {"kind": "unchanged", "text": "Liquidity remains"},
                {"kind": "removed", "text": "ample under low-coupon notes."},
                {"kind": "added", "text": "tight ahead of near-term debt refinancing."}
            ]
        })
        .to_string(),
        updated_at: now_ts,
        ..Default::default()
    }])
    .await
    .unwrap();
    db.upsert_macro_series_observations(&[
        MacroSeriesObservationRecord {
            series_id: "DGS5".into(),
            observation_date: Utc::now().date_naive().format("%Y-%m-%d").to_string(),
            value: 4.5,
            fetched_at: now_ts,
        },
        MacroSeriesObservationRecord {
            series_id: "BAMLH0A0HYM2".into(),
            observation_date: Utc::now().date_naive().format("%Y-%m-%d").to_string(),
            value: 4.5,
            fetched_at: now_ts,
        },
    ])
    .await
    .unwrap();

    let cfg = AppConfig {
        url_rewrites: vec![
            ("https://www.sec.gov".into(), "http://127.0.0.1:1".into()),
            ("https://data.sec.gov".into(), "http://127.0.0.1:1".into()),
            ("https://apewisdom.io".into(), "http://127.0.0.1:1".into()),
            (
                "https://news.google.com".into(),
                "http://127.0.0.1:1".into(),
            ),
            (
                "https://feeds.finance.yahoo.com".into(),
                "http://127.0.0.1:1".into(),
            ),
            (
                "https://seekingalpha.com".into(),
                "http://127.0.0.1:1".into(),
            ),
            ("https://wikimedia.org".into(), "http://127.0.0.1:1".into()),
            (
                "https://en.wikipedia.org".into(),
                "http://127.0.0.1:1".into(),
            ),
            ("https://cdn.finra.org".into(), "http://127.0.0.1:1".into()),
        ],
        retry_max_attempts: Some(0),
        crowd_timeout_ms: Some(150),
        ..AppConfig::default()
    };
    let svc = common::svc_with_config(cfg, db);
    let dossier = svc
        .build_ticker_dossier(&ticker, false, vec![])
        .await
        .unwrap();
    let expected: BTreeSet<String> = dossier.empirical_flags.iter().cloned().collect();
    assert!(expected.contains("buyback_mirage"), "{expected:?}");
    assert!(expected.contains("refinancing_cliff"), "{expected:?}");
    assert!(expected.contains("sloan_accruals_high"), "{expected:?}");

    // 1. CLI JSON
    let cli_val = serde_json::to_value(&dossier).unwrap();
    let cli_flags: BTreeSet<String> = cli_val["empirical_flags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert_eq!(cli_flags, expected);

    // 2. publisher.rs HTML & Markdown
    let html = render_watchlist_briefing_html(std::slice::from_ref(&dossier));
    let mut html_flags = BTreeSet::new();
    for part in html.split("data-flag=\"").skip(1) {
        if let Some((code, _)) = part.split_once('"') {
            html_flags.insert(code.to_string());
        }
    }
    assert_eq!(html_flags, expected);
    let md = render_watchlist_briefing_markdown(std::slice::from_ref(&dossier));
    for flag in &expected {
        assert!(md.contains(&format!("`{flag}`")), "markdown missing {flag}");
    }

    // 3. mcp.rs tool output
    let mcp_json = crowd_vs_cash::mcp::invoke_analyze_ticker_json(svc, "PRTY", false)
        .await
        .unwrap();
    let mcp_val: Value = serde_json::from_str(&mcp_json).unwrap();
    let mcp_flags: BTreeSet<String> = mcp_val["empirical_flags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert_eq!(mcp_flags, expected);
}
