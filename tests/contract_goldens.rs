#![expect(
    clippy::too_many_lines,
    reason = "integration test fixtures and scenario assertions exceed production line budget"
)]

use std::path::Path;

use chrono::{Duration, Utc};
use crowd_vs_cash::config::AppConfig;
use crowd_vs_cash::db::repo::{
    AnalystRecommendationRecord, CompanyValuationRecord, EarningsRecord, EpsEstimateSnapshotRecord,
    FilingTextDiffRecord, InsiderSyncMetaRecord, InsiderTxRecord, MacroSeriesObservationRecord,
    MarketQuoteRecord, RetailChatterRecord, SecXbrlQuarterRecord, TextEvidenceRecord,
    TickerMetadata, WikiSpikeAuditRecord,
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
    let today_date = chrono::NaiveDate::parse_from_str(today_str, "%Y-%m-%d").ok();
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
                    "window_start" => {
                        if let (Some(today), Some(s)) = (today_date, v.as_str())
                            && let Ok(dt) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
                        {
                            let days_ago = (today - dt).num_days();
                            *v = Value::String(format!("<TODAY-{days_ago}d>"));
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
        Value::String(s) => {
            if let Some(today) = today_date {
                if let Ok(dt) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d") {
                    let days_ago = (today - dt).num_days();
                    if (0..=10).contains(&days_ago) {
                        *s = format!("<TODAY-{days_ago}d>");
                    }
                } else if let Some((date_part, time_part)) = s.split_once('T')
                    && time_part.ends_with('Z')
                    && let Ok(dt) = chrono::NaiveDate::parse_from_str(date_part, "%Y-%m-%d")
                {
                    let days_ago = (today - dt).num_days();
                    if (0..=10).contains(&days_ago) {
                        *s = format!("<TODAY-{days_ago}d>T{time_part}");
                    }
                }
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
            .then_with(|| b.effective_filed_date.cmp(&a.effective_filed_date))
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
            "895e9a3750557a5594b9377a7784fe10355706ab7f948288ca634206e6a5895e",
            "c7b3f2950ee309211e974880a37ab358f56eff3c8c860075b4ba4e80fa065752",
        ),
        (
            "industrial",
            "0105ef60dad102cac146df1f46152962bab95ad214e56190f322073081970395",
            "9a089eee500d84885752144bd61235ef42e01dc4955ffd6bda03504bc487f4bb",
        ),
        (
            "reit",
            "6ff79beb061ed42c6348778f422eb9421723d1f1df1912b68395f5084e0a6cdb",
            "b563caf58199b5f3f78c76597f31618000e337eae71cef39a34befecb3e8ce3b",
        ),
        (
            "retailer_leases",
            "07ec71f5266b296b9104bbe551f5fab8d63dbb13bed5ab580656cb32dd04ecc7",
            "b176877914651b66aea9046482e8bbe10346b45cb44c583d1ca648775c473e78",
        ),
        (
            "saas_high_sbc",
            "6624265ff831a97e49cb69ef7ecba8f408b2869986043a4cd9b3e99795442773",
            "38ef0733e27c845c6cfd29ef1afcd5e0305aab6a995fb4cade984f28af99155b",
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
            "d5538256002362d383d49ccc07383971720d815497d538f4fb6c258849c61af0",
        ),
        (
            "schema_FundamentalContext",
            hash_json(&serde_json::to_value(schemars::schema_for!(FundamentalContext)).unwrap()),
            "917f9a67b3244c1f2864700ed5432fe898c1087f52148e2a94571b2b8d2aba13",
        ),
        (
            "schema_WatchlistScanRow",
            hash_json(&serde_json::to_value(schemars::schema_for!(WatchlistScanRow)).unwrap()),
            "8952b5a93c7da7bb15ada58d14e54511b667b74a050faf2c797890cc5fa3eab0",
        ),
        (
            "schema_SnapshotDiffReport",
            hash_json(&serde_json::to_value(schemars::schema_for!(SnapshotDiffReport)).unwrap()),
            "966e4ef60bb32d170cd92ec266d8c050b2fa5131b4fb5dd8bd1522082424893c",
        ),
        (
            "schema_DossierCompleteness",
            hash_json(&serde_json::to_value(schemars::schema_for!(DossierCompleteness)).unwrap()),
            "fe47f219e4aa96185eec931983d205d4d39033221f5def50befdd16e84c32ce2",
        ),
        (
            "schema_MacroDataCompleteness",
            hash_json(&serde_json::to_value(schemars::schema_for!(MacroDataCompleteness)).unwrap()),
            "3d3b6019c0616d722333643c2afa1a54a7ee1ef7225eebcdc0169d923aac8ae0",
        ),
        (
            "schema_MacroDiagnostics",
            hash_json(&serde_json::to_value(schemars::schema_for!(MacroDiagnostics)).unwrap()),
            "4b4c023864d93bd6ba33a58aacfc5f1d70aeca41372c72e60dbd2b65d4f122f1",
        ),
        (
            "schema_ForensicsStats",
            hash_json(&serde_json::to_value(schemars::schema_for!(ForensicsStats)).unwrap()),
            "33734ff81f0a1eb37fe7c76b658e865baecbf2d860e06150bcfe86e238177272",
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
    let fixed_ts = (today - Duration::days(1))
        .and_hms_opt(12, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp();
    let now_ts = now.timestamp();

    let acme = db
        .watch_ticker(
            &TickerMetadata {
                symbol: "ACME".into(),
                name: "Acme Corp".into(),
                cik: Some("0000123456".into()),
                wiki_slug: Some("Acme_Corp".into()),
                added_at: now_ts - 12 * 3_600,
            },
            "2026-12-01T00:00:00Z",
        )
        .await
        .unwrap();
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
        basic_shares: None,
        diluted_shares: Some(100_000_000.0),
        tax_expense_usd: None,
        pretax_income_usd: None,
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
        first_filed_date: None,
        effective_filed_date: String::new(),
        real_estate_gain_on_sale_usd: None,
        repurchased_shares: None,
        commercial_paper_usd: None,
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
        "fa50f8db62ba440dd7deafe54c7aa2bae4ba672d5e7f134decb4b751c64ba08d",
    );

    let forensics_ctx = svc.get_fundamental_forensics("ACME").await.unwrap();
    let mut f_val = serde_json::to_value(&forensics_ctx).unwrap();
    normalize_dynamic_fields(&mut f_val, &today_str);
    check_or_print(
        "service_get_fundamental_forensics",
        &hash_json(&f_val),
        "ad7db5643e62a59110f643c09d284667f3239d838f8c46a22d2ee462a1e82b33",
    );

    let scan = svc.scan_watchlist("flag_count", 25).await.unwrap();
    let mut s_val = serde_json::to_value(&scan).unwrap();
    normalize_dynamic_fields(&mut s_val, &today_str);
    check_or_print(
        "service_scan_watchlist",
        &hash_json(&s_val),
        "8c8f38c40b3ce343cfd6d3444ff3660eec935613b46bba6567f3662301cffe28",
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
        "3fc78005ca119a5f48acc858fa38e72e4476cd1f3a8eb7b90c8f8ad0eae0aecb",
    );

    let wdiff = svc.get_watchlist_diff(None).await.unwrap();
    let mut wd_val = serde_json::to_value(&wdiff).unwrap();
    normalize_dynamic_fields(&mut wd_val, &today_str);
    check_or_print(
        "service_get_watchlist_diff",
        &hash_json(&wd_val),
        "34d85540940441d70632b4cff2dea13b6026386b445202e61041432fdf4981cb",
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
    let ticker = db
        .watch_ticker(
            &TickerMetadata {
                symbol: "PRTY".into(),
                name: "Parity Corp".into(),
                cik: Some("0000999999".into()),
                wiki_slug: Some("Parity_Corp".into()),
                added_at: now_ts,
            },
            "2026-12-01T00:00:00Z",
        )
        .await
        .unwrap();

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
        basic_shares: None,
        diluted_shares: Some(shares),
        tax_expense_usd: None,
        pretax_income_usd: None,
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
        first_filed_date: None,
        effective_filed_date: String::new(),
        real_estate_gain_on_sale_usd: None,
        repurchased_shares: None,
        commercial_paper_usd: None,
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
    let expected: BTreeSet<String> = dossier
        .empirical_flags
        .iter()
        .map(|f| f.as_str().to_string())
        .collect();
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
    let mcp_res =
        crowd_vs_cash::mcp::invoke_get_dossier_for_test(svc, "PRTY", Some("summary"), Some(true))
            .await;
    assert_eq!(mcp_res.is_error, Some(false));
    let mcp_json = &mcp_res.content[0].as_text().unwrap().text;
    let mcp_val: Value = serde_json::from_str(mcp_json).unwrap();
    let mcp_flags: BTreeSet<String> = mcp_val["empirical_flags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert_eq!(mcp_flags, expected);
}

#[test]
fn mcp_tools_list_budget_and_annotations() {
    let tools = crowd_vs_cash::mcp::list_tools_for_test();
    assert!(tools.len() <= 5, "expected <= 5 tools, got {}", tools.len());
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
    assert_eq!(
        names,
        [
            "get_dossier",
            "get_filing_diff",
            "get_macro_regime",
            "scan_watchlist",
            "sync_ticker",
        ]
    );

    let serialized = serde_json::to_string(&serde_json::json!({ "tools": &tools })).unwrap();
    assert!(
        serialized.len() < 6_000,
        "tools/list payload {} bytes exceeds 6,000 byte limit",
        serialized.len()
    );

    for tool in &tools {
        assert!(
            tool.output_schema.is_none(),
            "tool {} must not emit outputSchema",
            tool.name
        );
        let ann = tool
            .annotations
            .as_ref()
            .unwrap_or_else(|| panic!("tool {} missing annotations", tool.name));
        assert_eq!(ann.destructive_hint, Some(false), "{}", tool.name);
        assert_eq!(ann.idempotent_hint, Some(true), "{}", tool.name);
        if tool.name == "sync_ticker" {
            assert_eq!(ann.read_only_hint, Some(false), "sync_ticker");
            assert_eq!(ann.open_world_hint, Some(true), "sync_ticker");
        } else {
            assert_eq!(ann.read_only_hint, Some(true), "{}", tool.name);
            assert_eq!(ann.open_world_hint, Some(false), "{}", tool.name);
        }
    }

    let check_enum = |tool_name: &str, prop: &str| {
        let tool = tools
            .iter()
            .find(|t| t.name == tool_name)
            .unwrap_or_else(|| panic!("missing tool {tool_name}"));
        let prop_obj = tool
            .input_schema
            .get("properties")
            .and_then(Value::as_object)
            .and_then(|p| p.get(prop))
            .and_then(Value::as_object)
            .unwrap_or_else(|| panic!("{tool_name} missing property {prop}"));
        let has_enum = prop_obj.get("enum").and_then(Value::as_array).is_some()
            || prop_obj
                .get("anyOf")
                .and_then(Value::as_array)
                .is_some_and(|arr| {
                    arr.iter()
                        .any(|b| b.get("enum").and_then(Value::as_array).is_some())
                });
        assert!(
            has_enum,
            "{tool_name}.{prop} must emit JSON Schema enum: {prop_obj:?}"
        );
    };
    check_enum("get_dossier", "section");
    check_enum("get_dossier", "since");
    check_enum("get_macro_regime", "section");
    check_enum("get_macro_regime", "diff");
    check_enum("scan_watchlist", "sort_by");
}

#[tokio::test]
async fn mcp_payload_budgets_provenance_and_archetype_exclusions() {
    use crowd_vs_cash::db::repo::{CftcCotRecord, SecAcuteEventKind, SecAcuteEventRecord};
    use crowd_vs_cash::mcp::{
        invoke_get_dossier_for_test, invoke_get_filing_diff_for_test,
        invoke_get_macro_regime_for_test, invoke_scan_watchlist_for_test,
    };

    let db = common::db().await;
    let config = AppConfig {
        finnhub_api_key: Some("test-fh".to_string()),
        fred_api_key: Some("test-fred".to_string()),
        ..AppConfig::default()
    };
    let svc = common::svc_with_config(config, db.clone());

    let now = Utc::now();
    let today = now.date_naive();
    let now_ts = now.timestamp();

    // 1. Seed rich ACME (GeneralCorporate) + BANK (BankOrInsurer) + 23 extra watchlist tickers
    db.watch_ticker(
        &TickerMetadata {
            symbol: "ACME".into(),
            name: "Acme Corp".into(),
            cik: Some("0000123456".into()),
            wiki_slug: Some("Acme_Corp".into()),
            added_at: now_ts,
        },
        "2026-12-01T00:00:00Z",
    )
    .await
    .unwrap();
    db.set_issuer_class("ACME", Some("general_corporate"))
        .await
        .unwrap();

    db.watch_ticker(
        &TickerMetadata {
            symbol: "BANK".into(),
            name: "First Bank Corp".into(),
            cik: Some("0000654321".into()),
            wiki_slug: Some("First_Bank".into()),
            added_at: now_ts - 40 * 86_400,
        },
        "2026-12-01T00:00:00Z",
    )
    .await
    .unwrap();
    db.set_issuer_class("BANK", Some("bank_or_insurer"))
        .await
        .unwrap();

    for idx in 1..=23 {
        let sym = format!("T{idx:02}");
        db.watch_ticker(
            &TickerMetadata {
                symbol: sym.clone(),
                name: format!("Ticker {idx} Corp"),
                cik: (idx != 1).then(|| format!("0000900{idx:03}")),
                wiki_slug: None,
                added_at: now_ts,
            },
            "2026-12-01T00:00:00Z",
        )
        .await
        .unwrap();
        db.upsert_market_quote(&MarketQuoteRecord {
            symbol: sym,
            source: "finnhub".into(),
            price: 50.0 + f64::from(idx),
            change: Some(0.5),
            change_pct: Some(1.0),
            high: None,
            low: None,
            open: None,
            prev_close: None,
            quote_ts: Some(now_ts),
            updated_at: now_ts,
        })
        .await
        .unwrap();
    }

    let daily: Vec<(String, i64)> = (0..35)
        .map(|i| {
            let d = (today - Duration::days(35 - i))
                .format("%Y-%m-%d")
                .to_string();
            (d, 1_500)
        })
        .collect();
    db.upsert_wiki_views("ACME", &daily).await.unwrap();
    db.upsert_wiki_views("BANK", &daily).await.unwrap();

    for sym in ["ACME", "BANK"] {
        let finra: Vec<(String, String, f64, f64, f64)> = (0..25)
            .map(|i| {
                let d = (today - Duration::days(25 - i))
                    .format("%Y-%m-%d")
                    .to_string();
                (sym.into(), d, 520.0, 1_000.0, 0.52)
            })
            .collect();
        db.upsert_finra_short_rows(&finra).await.unwrap();
        db.upsert_analyst_recommendations(&[AnalystRecommendationRecord {
            symbol: sym.into(),
            period: today.format("%Y-%m-%d").to_string(),
            strong_buy: 4,
            buy: 4,
            hold: 2,
            sell: 0,
            strong_sell: 0,
            updated_at: now_ts,
        }])
        .await
        .unwrap();
    }
    db.upsert_insider_sync_meta(&InsiderSyncMetaRecord {
        symbol: "BANK".into(),
        skipped_non_issuer_filings: 0,
        truncated_by_fetch_cap: false,
        updated_at: now_ts,
    })
    .await
    .unwrap();
    db.upsert_text_evidence(&[
        TextEvidenceRecord {
            id: "bank-n-1".into(),
            symbol: "BANK".into(),
            source: "google_news".into(),
            published_at: now_ts - 35 * 86_400,
            title_or_text: "First Bank Corp reports steady regional deposits - OutletA".into(),
            url: None,
        },
        TextEvidenceRecord {
            id: "bank-n-2".into(),
            symbol: "BANK".into(),
            source: "google_news".into(),
            published_at: now_ts - 3_600,
            title_or_text: "First Bank Corp declares quarterly dividend - OutletB".into(),
            url: None,
        },
    ])
    .await
    .unwrap();

    let trade_date = (today - Duration::days(2)).format("%Y-%m-%d").to_string();
    db.replace_insider_transactions_for_symbol(
        "ACME",
        &(today - Duration::days(90)).format("%Y-%m-%d").to_string(),
        &[InsiderTxRecord {
            accession_no: "0000123456-26-000007".into(),
            line_idx: 0,
            symbol: "ACME".into(),
            filing_date: trade_date.clone(),
            trade_date,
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

    for sym in ["ACME", "BANK"] {
        db.upsert_market_quote(&MarketQuoteRecord {
            symbol: sym.into(),
            source: "finnhub".into(),
            price: 105.0,
            change: Some(2.0),
            change_pct: Some(1.94),
            high: Some(106.0),
            low: Some(102.0),
            open: Some(103.0),
            prev_close: Some(103.0),
            quote_ts: Some(now_ts),
            updated_at: now_ts,
        })
        .await
        .unwrap();
        db.upsert_company_valuation(&CompanyValuationRecord {
            symbol: sym.into(),
            source: "finnhub".into(),
            currency: Some("USD".into()),
            finnhub_industry: Some("Machinery".into()),
            market_cap_usd: Some(10_500_000_000.0),
            shares_outstanding: Some(100_000_000.0),
            pe_ttm: Some(20.0),
            forward_pe: Some(18.0),
            pb_annual: Some(2.5),
            equity_p_fcf_ttm: Some(22.0),
            ev_to_ebitda_ttm: Some(14.0),
            operating_margin_ttm_pct: Some(20.0),
            week_52_high: Some(120.0),
            week_52_low: Some(80.0),
            series_json: Some(r#"{"pe":[["2022-12-31",18.0],["2023-12-31",20.0],["2024-12-31",21.0],["2025-12-31",25.0]],"pb":[["2022-12-31",1.8],["2023-12-31",2.0],["2024-12-31",2.1],["2025-12-31",2.5]],"ev_ebitda":[]}"#.to_string()),
            updated_at: now_ts,
        })
        .await
        .unwrap();
        let make_fy = |pe: &str| SecXbrlQuarterRecord {
            symbol: sym.into(),
            period_end: pe.into(),
            fiscal_period: "FY".into(),
            form: "10-K".into(),
            revenue_usd: Some(1_000_000_000.0),
            eps_diluted: Some(1.1),
            operating_income_usd: Some(200_000_000.0),
            da_usd: Some(50_000_000.0),
            net_income_usd: Some(110_000_000.0),
            ocf_usd: Some(250_000_000.0),
            capex_usd: Some(60_000_000.0),
            buybacks_usd: Some(40_000_000.0),
            cash_st_inv_usd: Some(300_000_000.0),
            total_debt_usd: Some(500_000_000.0),
            equity_usd: Some(900_000_000.0),
            basic_shares: None,
            diluted_shares: Some(100_000_000.0),
            tax_expense_usd: None,
            pretax_income_usd: None,
            total_assets_usd: Some(2_000_000_000.0),
            current_assets_usd: Some(800_000_000.0),
            current_liabilities_usd: Some(400_000_000.0),
            accounts_receivable_usd: Some(150_000_000.0),
            inventory_usd: Some(120_000_000.0),
            ppe_net_usd: Some(500_000_000.0),
            goodwill_intangibles_usd: Some(100_000_000.0),
            operating_lease_liability_usd: None,
            short_term_debt_usd: Some(50_000_000.0),
            sbc_usd: Some(30_000_000.0),
            interest_expense_usd: Some(20_000_000.0),
            cogs_usd: Some(500_000_000.0),
            sga_usd: Some(300_000_000.0),
            total_liabilities_usd: Some(1_100_000_000.0),
            dividends_paid_usd: Some(10_000_000.0),
            acquisitions_usd: None,
            debt_repayment_usd: None,
            debt_issuance_usd: None,
            cash_change_usd: None,
            preferred_stock_usd: None,
            minority_interest_usd: None,
            accession_no: Some(if sym == "ACME" {
                "0000123456-26-000002".into()
            } else {
                "0000654321-26-000002".into()
            }),
            fact_provenance_json: None,
            currency: Some("USD".into()),
            filed_date: Some("2026-02-15".into()),
            repurchased_shares: None,
            commercial_paper_usd: None,
            first_filed_date: None,
            effective_filed_date: String::new(),
            real_estate_gain_on_sale_usd: None,
            updated_at: now_ts,
        };
        db.upsert_sec_xbrl_quarters(&[make_fy("2024-12-31"), make_fy("2025-12-31")])
            .await
            .unwrap();
    }

    let link_poly = db
        .upsert_event_link(
            "ACME",
            "polymarket",
            "21742633143463906290569050155826241533067272736897614950488156847949938836455",
            "Will ACME win major contract in 2026?",
            "bullish",
            None,
        )
        .await
        .unwrap();
    db.insert_prediction_snapshot(link_poly.id, now_ts - 600, 0.62, Some(50_000.0), Some(0.02))
        .await
        .unwrap();
    let link_kalshi = db
        .upsert_event_link(
            "ACME",
            "kalshi",
            "KXACME-26",
            "ACME beats Q4 guidance?",
            "bullish",
            None,
        )
        .await
        .unwrap();
    db.insert_prediction_snapshot(
        link_kalshi.id,
        now_ts - 600,
        0.54,
        Some(40_000.0),
        Some(0.02),
    )
    .await
    .unwrap();

    // Seed dense headlines, diffs, and acute events to stress summary payload trimming
    let mut stress_diffs = vec![FilingTextDiffRecord {
        symbol: "ACME".into(),
        form: "10-K".into(),
        period_key: "FY2025".into(),
        item_code: "risk_factors".into(),
        accession_no: "0000123456-26-000010".into(),
        prev_accession: Some("0000123456-25-000010".into()),
        filing_date: "2026-02-20".into(),
        added_paragraphs: 2,
        removed_paragraphs: 1,
        jaccard_churn: Some(0.18),
        risk_keywords: Some("material weakness,going concern,debt covenant".into()),
        excerpt: Some("Added risk factor text. ".repeat(30)),
        thesis_drift_excerpt: Some("Thesis drift text. ".repeat(25)),
        extraction_confidence: "full".into(),
        provenance_json: "{}".into(),
        updated_at: now_ts,
        ..Default::default()
    }];
    for i in 1..=3 {
        stress_diffs.push(FilingTextDiffRecord {
            symbol: "ACME".into(),
            form: "10-Q".into(),
            period_key: format!("2025Q{i}"),
            item_code: format!("mda_q{i}"),
            accession_no: format!("0000123456-25-00002{i}"),
            prev_accession: None,
            filing_date: format!("2025-0{i}-15"),
            added_paragraphs: 1,
            removed_paragraphs: 0,
            jaccard_churn: Some(0.12),
            risk_keywords: Some("liquidity".into()),
            excerpt: Some("Quarterly MD&A excerpt.".into()),
            thesis_drift_excerpt: None,
            extraction_confidence: "full".into(),
            provenance_json: "{}".into(),
            updated_at: now_ts,
            ..Default::default()
        });
    }
    db.upsert_filing_text_diffs(&stress_diffs).await.unwrap();

    let mut acute_list: Vec<SecAcuteEventRecord> = (0..4)
        .map(|i| SecAcuteEventRecord {
            symbol: "ACME".into(),
            accession_no: format!("0000123456-26-00001{i}"),
            event_kind: SecAcuteEventKind::Item203DirectFinancialObligation,
            form: "8-K".into(),
            item_code: Some("2.03".into()),
            filing_date: (today - Duration::days(3 + i))
                .format("%Y-%m-%d")
                .to_string(),
            acceptance_datetime: None,
            details: crowd_vs_cash::db::repo::AcuteEventDetails {
                obligation_principal_usd: Some(150_000_000.0),
                obligation_distress_indicator: Some(false),
                ..Default::default()
            },
            updated_at: now_ts,
            ..Default::default()
        })
        .collect();
    acute_list.push(SecAcuteEventRecord {
        symbol: "ACME".into(),
        accession_no: "0000123456-26-000144".into(),
        event_kind: SecAcuteEventKind::Form144PlannedSale,
        form: "144".into(),
        item_code: None,
        filing_date: (today - Duration::days(2)).format("%Y-%m-%d").to_string(),
        details: crowd_vs_cash::db::repo::AcuteEventDetails {
            seller_name: Some("JOHN EXEC".into()),
            seller_relationship: Some("Officer".into()),
            planned_shares: Some(25_000.0),
            planned_value_usd: Some(2_625_000.0),
            is_10b5_1: Some(true),
            approx_sale_date: Some((today - Duration::days(1)).format("%Y-%m-%d").to_string()),
            ..Default::default()
        },
        updated_at: now_ts,
        ..Default::default()
    });
    db.upsert_sec_acute_events(&acute_list).await.unwrap();

    let acme_topics = [
        "beats quarterly operating margin target",
        "expands Midwest industrial robotics plant",
        "renews revolving credit facility terms",
        "appoints new chief supply chain officer",
        "wins multiyear defense logistics award",
        "settles supplier warranty arbitration",
        "launches automated warehouse software",
        "updates full-year capital spending outlook",
    ];
    let dense_news: Vec<TextEvidenceRecord> = acme_topics
        .iter()
        .enumerate()
        .map(|(idx, topic)| {
            let i = i64::try_from(idx + 1).unwrap_or(1);
            TextEvidenceRecord {
                id: format!("news{i}"),
                symbol: "ACME".into(),
                source: "google_news".into(),
                published_at: now_ts - 3_600 * i,
                title_or_text: format!("Acme Corp {topic} - Outlet{i}"),
                url: Some(format!("https://example.com/acme/{i}")),
            }
        })
        .collect();
    db.upsert_text_evidence(&dense_news).await.unwrap();

    db.upsert_macro_series_observations(&[
        MacroSeriesObservationRecord {
            series_id: "BAMLH0A0HYM2".into(),
            observation_date: (today - Duration::days(30)).format("%Y-%m-%d").to_string(),
            value: 3.00,
            fetched_at: now_ts,
        },
        MacroSeriesObservationRecord {
            series_id: "BAMLH0A0HYM2".into(),
            observation_date: today.format("%Y-%m-%d").to_string(),
            value: 3.25,
            fetched_at: now_ts,
        },
        MacroSeriesObservationRecord {
            series_id: "T10Y2Y".into(),
            observation_date: (today - Duration::days(30)).format("%Y-%m-%d").to_string(),
            value: 0.25,
            fetched_at: now_ts,
        },
        MacroSeriesObservationRecord {
            series_id: "T10Y2Y".into(),
            observation_date: today.format("%Y-%m-%d").to_string(),
            value: 0.42,
            fetched_at: now_ts,
        },
    ])
    .await
    .unwrap();
    db.upsert_cftc_cot_reports(&[
        CftcCotRecord {
            contract_code: "13874A".into(),
            report_date: (today - Duration::days(32)).format("%Y-%m-%d").to_string(),
            market_name: "E-MINI S&P 500".into(),
            open_interest: 2_000_000.0,
            noncomm_long: 380_000.0,
            noncomm_short: 360_000.0,
            noncomm_net: 20_000.0,
            comm_long: None,
            comm_short: None,
            updated_at: now_ts,
            ..Default::default()
        },
        CftcCotRecord {
            contract_code: "13874A".into(),
            report_date: (today - Duration::days(4)).format("%Y-%m-%d").to_string(),
            market_name: "E-MINI S&P 500".into(),
            open_interest: 2_000_000.0,
            noncomm_long: 400_000.0,
            noncomm_short: 350_000.0,
            noncomm_net: 50_000.0,
            comm_long: None,
            comm_short: None,
            updated_at: now_ts,
            ..Default::default()
        },
    ])
    .await
    .unwrap();

    // Assert get_dossier ACME budget, hoisted edgar_url_base, and D-12 acute event fields
    let dos_res = invoke_get_dossier_for_test(svc.clone(), "ACME", None, None).await;
    assert_eq!(dos_res.is_error, Some(false), "ACME dossier must succeed");
    let dos_txt = &dos_res.content[0].as_text().unwrap().text;
    assert!(
        dos_txt.len() <= 6_250,
        "default get_dossier {} bytes exceeds 6,250 byte limit",
        dos_txt.len()
    );
    let dos_val: Value = serde_json::from_str(dos_txt).unwrap();
    assert!(dos_val["as_of_utc"].is_string());
    assert!(dos_val["cache_age_hours"].is_number());
    assert_eq!(dos_val["is_stale"], false);
    assert!(
        dos_val["attention"]["wiki_as_of"].is_string(),
        "ACME must emit wiki_as_of"
    );
    assert!(
        dos_val.get("truncated").is_none(),
        "truncated must be false/omitted"
    );
    assert!(
        !dos_val["filing_diffs_preview"]
            .as_array()
            .unwrap()
            .is_empty(),
        "filing_diffs_preview must remain intact"
    );
    assert_eq!(
        dos_val["untrusted_text"]["headlines"]["rows"]
            .as_array()
            .unwrap()
            .len(),
        5,
        "summary untrusted_text must have 5 rows intact"
    );
    assert_eq!(
        dos_val["edgar_url_base"],
        "https://www.sec.gov/Archives/edgar/data/123456/"
    );
    assert!(dos_val.get("last_synced_edgar_url").is_none());
    assert!(dos_val["valuation"]["net_debt_mrq_usd"].is_number());
    assert!(dos_val["valuation"]["ev_ebit_ttm_x"].is_number());
    assert!(dos_val["forensics"]["fcf_ttm_usd"].is_number());
    assert!(dos_val["forensics"].get("xbrl_edgar_url").is_none());
    assert!(
        dos_val["positioning"]["ins_notable"][0]
            .get("edgar_url")
            .is_none()
    );
    let acute = dos_val["forensics"]["acute_events_90d"].as_array().unwrap();
    let item_203 = acute.iter().find(|e| e["form"] == "8-K").unwrap();
    assert_eq!(item_203["obligation_principal_usd"], 150_000_000.0);
    assert!(item_203.get("edgar_url").is_none());
    let form_144 = acute.iter().find(|e| e["form"] == "144").unwrap();
    assert_eq!(form_144["planned_value_usd"], 2_625_000.0);
    assert_eq!(form_144["seller_name"], "JOHN EXEC");
    let pm_contracts = dos_val["positioning"]["pm_contracts"].as_array().unwrap();
    assert!(!pm_contracts.is_empty());
    let poly_entry = pm_contracts
        .iter()
        .find(|c| c["venue"] == "Polymarket")
        .expect("Polymarket contract should use capitalized venue name");
    assert!(
        poly_entry.get("url").is_none(),
        "numeric Polymarket token ID without url must omit broken /event/ URL"
    );
    let kalshi_entry = pm_contracts
        .iter()
        .find(|c| c["venue"] == "Kalshi")
        .expect("Kalshi contract should use capitalized venue name");
    assert_eq!(kalshi_entry["url"], "https://kalshi.com/markets/kxacme-26");

    // Assert ticker without CIK omits missing insider totals rather than coercing to 0.0
    let t01_res = invoke_get_dossier_for_test(svc.clone(), "T01", None, None).await;
    assert_eq!(t01_res.is_error, Some(false));
    let t01_val: Value = serde_json::from_str(&t01_res.content[0].as_text().unwrap().text).unwrap();
    assert_eq!(t01_val["positioning"]["ins_status"], "missing");
    assert!(
        t01_val["positioning"]
            .get("ins_disc_buys_90d_usd")
            .is_none()
    );
    assert!(
        t01_val["positioning"]
            .get("ins_disc_sells_90d_usd")
            .is_none()
    );
    assert!(
        t01_val["positioning"]
            .get("ins_10b5_1_sells_90d_usd")
            .is_none()
    );

    // Assert BANK omits industrial FCF/EV-EBITDA/NetDebt, groups not_applicable < 15% and <= 2,450 bytes, and omits active_warnings when fresh/healthy
    let bank_res = invoke_get_dossier_for_test(svc.clone(), "BANK", None, None).await;
    assert_eq!(bank_res.is_error, Some(false));
    let bank_txt = &bank_res.content[0].as_text().unwrap().text;
    assert!(
        bank_txt.len() <= 2_450,
        "BANK summary {} bytes exceeds 2,450 byte limit",
        bank_txt.len()
    );
    let bank_val: Value = serde_json::from_str(bank_txt).unwrap();
    assert_eq!(bank_val["confidence_cap"], "high", "{bank_val}");
    assert!(
        bank_val.get("active_warnings").is_none(),
        "fresh/healthy BANK must omit active_warnings: {}",
        bank_val
    );
    let bank_na = bank_val["not_applicable"].as_array().unwrap();
    assert!(!bank_na.is_empty(), "bank must populate not_applicable");
    let na_bytes = serde_json::to_string(&bank_val["not_applicable"])
        .unwrap()
        .len();
    assert!(
        na_bytes * 100 < bank_txt.len() * 15,
        "not_applicable {na_bytes} bytes >= 15% of {} bytes",
        bank_txt.len()
    );
    assert!(
        bank_na.iter().any(|g| {
            g["reason"] == "bank_or_insurer"
                && g["metrics"]
                    .as_array()
                    .is_some_and(|m| m.iter().any(|v| v == "net_debt_mrq_usd"))
        }),
        "bank not_applicable should group net_debt_mrq_usd under bank_or_insurer: {bank_na:?}"
    );
    assert!(bank_val["valuation"].get("net_debt_mrq_usd").is_none());
    assert!(bank_val["valuation"].get("ev_ebitda_ttm_x").is_none());
    assert!(bank_val["valuation"].get("ev_ebit_ttm_x").is_none());
    assert!(bank_val["forensics"].get("fcf_ttm_usd").is_none());

    // Assert 25-row scan_watchlist stays < 6,000 bytes
    let scan_res = invoke_scan_watchlist_for_test(svc.clone(), "flag_count", 25, None).await;
    assert_eq!(scan_res.is_error, Some(false));
    let scan_txt = &scan_res.content[0].as_text().unwrap().text;
    assert!(
        scan_txt.len() < 6_000,
        "25-row scan_watchlist {} bytes exceeds 6,000 byte limit",
        scan_txt.len()
    );
    let scan_val: Value = serde_json::from_str(scan_txt).unwrap();
    assert_eq!(scan_val["tracked_count"], 25);

    // Assert get_filing_diff hoists edgar_url_base and preserves accession_no/prev_accession
    let diff_res =
        invoke_get_filing_diff_for_test(svc.clone(), "ACME", Some("risk_factors"), Some(5), None)
            .await;
    assert_eq!(diff_res.is_error, Some(false));
    let diff_val: Value =
        serde_json::from_str(&diff_res.content[0].as_text().unwrap().text).unwrap();
    assert_eq!(
        diff_val["edgar_url_base"],
        "https://www.sec.gov/Archives/edgar/data/123456/"
    );
    assert_eq!(diff_val["diffs"][0]["accession_no"], "0000123456-26-000010");
    assert_eq!(
        diff_val["diffs"][0]["prev_accession"],
        "0000123456-25-000010"
    );
    assert!(diff_val["diffs"][0].get("edgar_url").is_none());
    assert!(diff_val["diffs"][0].get("prev_edgar_url").is_none());

    // Assert get_macro_regime stays <= 7,500 bytes (even with 30d diff) with historical_diff & cot_positioning intact
    let macro_res = invoke_get_macro_regime_for_test(svc, Some("summary"), Some("30d"), None).await;
    assert_eq!(macro_res.is_error, Some(false));
    let macro_txt = &macro_res.content[0].as_text().unwrap().text;
    assert!(
        macro_txt.len() <= 7_500,
        "get_macro_regime summary {} bytes exceeds 7,500 byte limit",
        macro_txt.len()
    );
    let macro_val: Value = serde_json::from_str(macro_txt).unwrap();
    assert!(
        macro_val.get("truncated").is_none(),
        "truncated must be false/omitted"
    );
    assert!(
        macro_val["historical_diff"].is_object(),
        "historical_diff must be present"
    );
    assert!(
        !macro_val["cot_positioning"].as_array().unwrap().is_empty(),
        "cot_positioning must remain intact"
    );
    assert_eq!(
        macro_val["fred_series"]["columns"],
        serde_json::json!([
            "id", "obs_date", "val", "unit", "chg_4w", "pctl_52w", "band"
        ])
    );
    assert!(macro_val["synthesis"].get("banner_lines").is_none());
    assert!(
        macro_val["allowed_verdicts"]
            .as_array()
            .is_some_and(|a| !a.is_empty()),
        "macro must emit allowed_verdicts"
    );
    assert!(
        macro_val["active_warnings"].as_array().is_some_and(|a| a
            .iter()
            .any(|v| v.as_str().is_some_and(|s| s.starts_with("confidence_cap=")))),
        "degraded macro must emit active_warnings"
    );
    assert!(
        macro_val["falsification_anchors"]
            .as_array()
            .is_some_and(|a| !a.is_empty()),
        "macro must emit falsification_anchors"
    );
}

#[tokio::test]
async fn mcp_staleness_gate_returns_is_error_and_allows_stale_override() {
    use crowd_vs_cash::mcp::{
        invoke_get_dossier_for_test, invoke_get_filing_diff_for_test,
        invoke_get_macro_regime_for_test, invoke_scan_watchlist_for_test,
    };

    let db = common::db().await;
    let svc = common::svc_with_config(AppConfig::default(), db.clone());
    let now_ts = Utc::now().timestamp();
    let stale_mkt_ts = now_ts - 36 * 3600;
    let stale_sec_ts = now_ts - 10 * 24 * 3600;

    // 1. Missing cache -> isError: true with structured JSON McpErrorPayload
    let miss_res = invoke_get_dossier_for_test(svc.clone(), "MISS", None, Some(false)).await;
    assert_eq!(miss_res.is_error, Some(true));
    let miss_err: Value =
        serde_json::from_str(&miss_res.content[0].as_text().unwrap().text).unwrap();
    assert_eq!(miss_err["code"], "cache_missing", "{miss_err}");
    assert_eq!(miss_err["retry_with"]["tool"], "sync_ticker", "{miss_err}");
    assert_eq!(
        miss_err["retry_with"]["args"]["ticker"], "MISS",
        "{miss_err}"
    );
    assert_eq!(miss_err["retry_with"]["or_allow_stale"], true, "{miss_err}");

    // 2. Stale market cache (36h > 24h) -> isError: true when allow_stale=false, ok + is_stale=true when true
    db.watch_ticker(
        &TickerMetadata {
            symbol: "OLD".into(),
            name: "Old Corp".into(),
            cik: Some("0000111111".into()),
            wiki_slug: None,
            added_at: stale_mkt_ts,
        },
        "2026-12-01T00:00:00Z",
    )
    .await
    .unwrap();
    db.upsert_market_quote(&MarketQuoteRecord {
        symbol: "OLD".into(),
        source: "finnhub".into(),
        price: 25.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(stale_mkt_ts),
        updated_at: stale_mkt_ts,
    })
    .await
    .unwrap();

    let old_err = invoke_get_dossier_for_test(svc.clone(), "OLD", None, Some(false)).await;
    assert_eq!(old_err.is_error, Some(true));
    let old_err_val: Value =
        serde_json::from_str(&old_err.content[0].as_text().unwrap().text).unwrap();
    assert_eq!(old_err_val["code"], "cache_stale", "{old_err_val}");
    assert!(old_err_val["cache_age_hours"].as_f64().unwrap() >= 35.0);

    let old_ok = invoke_get_dossier_for_test(svc.clone(), "OLD", None, Some(true)).await;
    assert_eq!(old_ok.is_error, Some(false));
    let old_val: Value = serde_json::from_str(&old_ok.content[0].as_text().unwrap().text).unwrap();
    assert_eq!(old_val["is_stale"], true);
    assert!(old_val["cache_age_hours"].as_f64().unwrap() >= 35.0);

    // 3. Stale SEC cache (>7d) even with fresh quote -> isError: true
    db.watch_ticker(
        &TickerMetadata {
            symbol: "SECO".into(),
            name: "Sec Old Corp".into(),
            cik: Some("0000222222".into()),
            wiki_slug: None,
            added_at: stale_sec_ts,
        },
        "2026-12-01T00:00:00Z",
    )
    .await
    .unwrap();
    db.upsert_market_quote(&MarketQuoteRecord {
        symbol: "SECO".into(),
        source: "finnhub".into(),
        price: 42.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(now_ts),
        updated_at: now_ts,
    })
    .await
    .unwrap();
    db.upsert_filing_text_diffs(&[FilingTextDiffRecord {
        symbol: "SECO".into(),
        form: "10-K".into(),
        period_key: "FY2025".into(),
        item_code: "risk_factors".into(),
        accession_no: "0000222222-26-000001".into(),
        prev_accession: None,
        filing_date: "2026-02-01".into(),
        added_paragraphs: 1,
        removed_paragraphs: 0,
        jaccard_churn: Some(0.1),
        risk_keywords: None,
        excerpt: Some("Risk".into()),
        extraction_confidence: "full".into(),
        provenance_json: "{}".into(),
        updated_at: stale_sec_ts,
        ..Default::default()
    }])
    .await
    .unwrap();

    let sec_diff_err =
        invoke_get_filing_diff_for_test(svc.clone(), "SECO", None, None, Some(false)).await;
    assert_eq!(sec_diff_err.is_error, Some(true));
    let sec_diff_msg = &sec_diff_err.content[0].as_text().unwrap().text;
    assert!(
        !sec_diff_msg.contains("is 0.0h old"),
        "stale SEC + fresh quote must report stale SEC age, got: {sec_diff_msg}"
    );
    assert!(
        sec_diff_msg.contains("240.0h old"),
        "expected ~240h age in stale SEC message, got: {sec_diff_msg}"
    );
    let sec_dos_err = invoke_get_dossier_for_test(svc.clone(), "SECO", None, Some(false)).await;
    assert_eq!(sec_dos_err.is_error, Some(true));
    let sec_dos_msg = &sec_dos_err.content[0].as_text().unwrap().text;
    assert!(sec_dos_msg.contains("240.0h old"), "{sec_dos_msg}");

    let sec_diff_ok =
        invoke_get_filing_diff_for_test(svc.clone(), "SECO", None, None, Some(true)).await;
    assert_eq!(sec_diff_ok.is_error, Some(false));
    let sec_diff_val: Value =
        serde_json::from_str(&sec_diff_ok.content[0].as_text().unwrap().text).unwrap();
    assert_eq!(sec_diff_val["is_stale"], true);
    assert!(sec_diff_val["cache_age_hours"].as_f64().unwrap() >= 239.0);

    // 4. Stale macro cache -> isError: true when allow_stale=false, ok + is_stale=true when true
    db.upsert_macro_series_observations(&[MacroSeriesObservationRecord {
        series_id: "T10Y2Y".into(),
        observation_date: "2026-12-01".into(),
        value: 0.25,
        fetched_at: stale_mkt_ts,
    }])
    .await
    .unwrap();

    let macro_err =
        invoke_get_macro_regime_for_test(svc.clone(), Some("summary"), None, Some(false)).await;
    assert_eq!(macro_err.is_error, Some(true));
    assert!(
        macro_err.content[0]
            .as_text()
            .unwrap()
            .text
            .contains("sync_ticker(include_macro=true)")
    );
    let macro_ok =
        invoke_get_macro_regime_for_test(svc.clone(), Some("summary"), None, Some(true)).await;
    assert_eq!(macro_ok.is_error, Some(false));
    let macro_val: Value =
        serde_json::from_str(&macro_ok.content[0].as_text().unwrap().text).unwrap();
    assert_eq!(macro_val["is_stale"], true);

    // 5. Mixed-freshness watchlist (1 fresh ticker + OLD/SECO stale tickers) must fail with allow_stale=false
    db.watch_ticker(
        &TickerMetadata {
            symbol: "FRESH".into(),
            name: "Fresh Corp".into(),
            cik: Some("0000333333".into()),
            wiki_slug: None,
            added_at: now_ts,
        },
        "2026-12-01T00:00:00Z",
    )
    .await
    .unwrap();
    db.upsert_market_quote(&MarketQuoteRecord {
        symbol: "FRESH".into(),
        source: "finnhub".into(),
        price: 99.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(now_ts),
        updated_at: now_ts,
    })
    .await
    .unwrap();

    let scan_err = invoke_scan_watchlist_for_test(svc.clone(), "flag_count", 25, Some(false)).await;
    assert_eq!(scan_err.is_error, Some(true));
    let scan_err_msg = &scan_err.content[0].as_text().unwrap().text;
    assert!(
        !scan_err_msg.contains("is 0.0h old"),
        "mixed watchlist must report stalest age, got: {scan_err_msg}"
    );
    assert!(scan_err_msg.contains("240.0h old"), "{scan_err_msg}");

    let scan_ok = invoke_scan_watchlist_for_test(svc, "flag_count", 25, Some(true)).await;
    assert_eq!(scan_ok.is_error, Some(false));
    let scan_val: Value =
        serde_json::from_str(&scan_ok.content[0].as_text().unwrap().text).unwrap();
    assert_eq!(scan_val["is_stale"], true);
    assert!(scan_val["cache_age_hours"].as_f64().unwrap() >= 239.0);
}

#[tokio::test]
async fn mcp_retailer_leases_emits_lease_adjusted_net_cash() {
    use crowd_vs_cash::mcp::invoke_get_dossier_for_test;

    let db = common::db().await;
    let config = AppConfig {
        finnhub_api_key: Some("test-fh".to_string()),
        ..AppConfig::default()
    };
    let svc = common::svc_with_config(config, db.clone());
    let now = Utc::now();
    let now_ts = now.timestamp();
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));

    // 1. Seed RETL from real retailer_leases XBRL fixture
    let retl_raw = std::fs::read_to_string(
        manifest_dir.join("tests/fixtures/xbrl/retailer_leases/companyfacts.json"),
    )
    .unwrap();
    db.upsert_cached_ticker(&TickerMetadata {
        symbol: "RETL".into(),
        name: "Retailer Leases Corp".into(),
        cik: Some("0000444444".into()),
        wiki_slug: None,
        added_at: now_ts,
    })
    .await
    .unwrap();
    let retl_xbrl = parse_xbrl_company_facts_json(&retl_raw, "RETL").unwrap();
    db.upsert_sec_xbrl_quarters(&retl_xbrl).await.unwrap();
    db.upsert_market_quote(&MarketQuoteRecord {
        symbol: "RETL".into(),
        source: "finnhub".into(),
        price: 50.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(now_ts),
        updated_at: now_ts,
    })
    .await
    .unwrap();
    db.upsert_company_valuation(&CompanyValuationRecord {
        symbol: "RETL".into(),
        source: "finnhub".into(),
        currency: Some("USD".into()),
        finnhub_industry: Some("Specialty Retail".into()),
        market_cap_usd: Some(2_000_000_000.0),
        shares_outstanding: Some(40_000_000.0),
        pe_ttm: Some(14.0),
        forward_pe: Some(12.5),
        pb_annual: Some(2.2),
        equity_p_fcf_ttm: Some(20.0),
        ev_to_ebitda_ttm: Some(8.5),
        operating_margin_ttm_pct: Some(8.0),
        week_52_high: Some(60.0),
        week_52_low: Some(40.0),
        series_json: None,
        updated_at: now_ts,
    })
    .await
    .unwrap();

    let retl_res =
        invoke_get_dossier_for_test(svc.clone(), "RETL", Some("summary"), Some(true)).await;
    assert_eq!(retl_res.is_error, Some(false));
    let retl_txt = &retl_res.content[0].as_text().unwrap().text;
    assert!(
        retl_txt.len() <= 5_800,
        "dossier summary {} > 5800",
        retl_txt.len()
    );
    let retl_val: Value = serde_json::from_str(retl_txt).unwrap();
    assert!(
        retl_val["allowed_verdicts"]
            .as_array()
            .is_some_and(|a| !a.is_empty()),
        "dossier must emit allowed_verdicts"
    );
    assert!(
        retl_val["active_warnings"].as_array().is_some_and(|a| a
            .iter()
            .any(|v| v.as_str().is_some_and(|s| s.starts_with("confidence_cap=")))),
        "degraded dossier must emit active_warnings"
    );
    assert!(
        retl_val["falsification_anchors"]
            .as_array()
            .is_some_and(|a| !a.is_empty()),
        "dossier must emit falsification_anchors"
    );
    assert!(retl_val["valuation"]["ev_to_mcap_x"].as_f64().is_some());
    assert!(
        retl_val["archetype_tags"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t == "retailer_leases"),
        "expected retailer_leases tag, got: {:?}",
        retl_val["archetype_tags"]
    );
    let net_debt = retl_val["valuation"]["net_debt_mrq_usd"].as_f64().unwrap();
    let lease = retl_val["valuation"]["operating_lease_mrq_usd"]
        .as_f64()
        .unwrap();
    let lease_adj = retl_val["valuation"]["net_debt_lease_adjusted_usd"]
        .as_f64()
        .expect("retailer_leases should emit net_debt_lease_adjusted_usd");
    assert!(
        (lease_adj - (net_debt + lease)).abs() < 0.02,
        "expected net_debt + lease, got {lease_adj} vs {}",
        net_debt + lease
    );
    assert!(
        retl_val["valuation"]
            .get("net_cash_lease_adjusted_usd")
            .is_none(),
        "deprecated net_cash_lease_adjusted_usd must not be emitted"
    );

    // 2. Seed INDU from industrial fixture (no operating leases) and verify net_debt_lease_adjusted_usd is omitted
    let indu_raw = std::fs::read_to_string(
        manifest_dir.join("tests/fixtures/xbrl/industrial/companyfacts.json"),
    )
    .unwrap();
    db.upsert_cached_ticker(&TickerMetadata {
        symbol: "INDU".into(),
        name: "Industrial Corp".into(),
        cik: Some("0000555555".into()),
        wiki_slug: None,
        added_at: now_ts,
    })
    .await
    .unwrap();
    let indu_xbrl = parse_xbrl_company_facts_json(&indu_raw, "INDU").unwrap();
    db.upsert_sec_xbrl_quarters(&indu_xbrl).await.unwrap();
    db.upsert_market_quote(&MarketQuoteRecord {
        symbol: "INDU".into(),
        source: "finnhub".into(),
        price: 100.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(now_ts),
        updated_at: now_ts,
    })
    .await
    .unwrap();
    let indu_res = invoke_get_dossier_for_test(svc, "INDU", Some("summary"), Some(true)).await;
    assert_eq!(indu_res.is_error, Some(false));
    let indu_val: Value =
        serde_json::from_str(&indu_res.content[0].as_text().unwrap().text).unwrap();
    assert!(
        indu_val["valuation"]
            .get("net_debt_lease_adjusted_usd")
            .is_none(),
        "issuer without operating leases must omit net_debt_lease_adjusted_usd"
    );
}

#[tokio::test]
async fn skill_dry_run_payload_keys_align_with_memo_structure() {
    use crowd_vs_cash::db::repo::{CftcCotRecord, SecAcuteEventKind, SecAcuteEventRecord};
    use crowd_vs_cash::mcp::{
        invoke_get_dossier_for_test, invoke_get_filing_diff_for_test,
        invoke_get_macro_regime_for_test,
    };

    let db = common::db().await;
    let svc = common::svc_with_config(
        AppConfig {
            finnhub_api_key: Some("test-fh".into()),
            fred_api_key: Some("test-fred".into()),
            ..AppConfig::default()
        },
        db.clone(),
    );
    let now = Utc::now();
    let today = now.date_naive();
    let now_ts = now.timestamp();

    for (sym, name, cik, cls) in [
        ("ACME", "Acme Corp", "0000123456", "general_corporate"),
        ("BANK", "First Bank Corp", "0000654321", "bank_or_insurer"),
        ("REIT", "Sample REIT", "0000777777", "reit"),
    ] {
        db.watch_ticker(
            &TickerMetadata {
                symbol: sym.into(),
                name: name.into(),
                cik: Some(cik.into()),
                wiki_slug: Some(format!("{sym}_Corp")),
                added_at: now_ts - 40 * 86_400,
            },
            "2026-12-01T00:00:00Z",
        )
        .await
        .unwrap();
        db.set_issuer_class(sym, Some(cls)).await.unwrap();
        let daily: Vec<(String, i64)> = (0..35)
            .map(|i| {
                (
                    (today - Duration::days(35 - i))
                        .format("%Y-%m-%d")
                        .to_string(),
                    1_500,
                )
            })
            .collect();
        db.upsert_wiki_views(sym, &daily).await.unwrap();
        let finra: Vec<(String, String, f64, f64, f64)> = (0..25)
            .map(|i| {
                (
                    sym.into(),
                    (today - Duration::days(25 - i))
                        .format("%Y-%m-%d")
                        .to_string(),
                    520.0,
                    1_000.0,
                    0.52,
                )
            })
            .collect();
        db.upsert_finra_short_rows(&finra).await.unwrap();
        db.upsert_analyst_recommendations(&[AnalystRecommendationRecord {
            symbol: sym.into(),
            period: today.format("%Y-%m-%d").to_string(),
            strong_buy: 4,
            buy: 4,
            hold: 2,
            sell: 0,
            strong_sell: 0,
            updated_at: now_ts,
        }])
        .await
        .unwrap();
        db.upsert_market_quote(&MarketQuoteRecord {
            symbol: sym.into(),
            source: "finnhub".into(),
            price: 105.0,
            change: Some(2.0),
            change_pct: Some(1.94),
            high: Some(106.0),
            low: Some(102.0),
            open: Some(103.0),
            prev_close: Some(103.0),
            quote_ts: Some(now_ts),
            updated_at: now_ts,
        })
        .await
        .unwrap();
        db.upsert_company_valuation(&CompanyValuationRecord {
            symbol: sym.into(),
            source: "finnhub".into(),
            currency: Some("USD".into()),
            finnhub_industry: Some(if sym == "REIT" { "REIT" } else { "Machinery" }.into()),
            market_cap_usd: Some(10_500_000_000.0),
            shares_outstanding: Some(100_000_000.0),
            pe_ttm: Some(20.0),
            forward_pe: Some(18.0),
            pb_annual: Some(2.5),
            equity_p_fcf_ttm: Some(22.0),
            ev_to_ebitda_ttm: Some(14.0),
            operating_margin_ttm_pct: Some(20.0),
            week_52_high: Some(120.0),
            week_52_low: Some(80.0),
            series_json: None,
            updated_at: now_ts,
        })
        .await
        .unwrap();
        db.upsert_insider_sync_meta(&InsiderSyncMetaRecord {
            symbol: sym.into(),
            skipped_non_issuer_filings: 0,
            truncated_by_fetch_cap: false,
            updated_at: now_ts,
        })
        .await
        .unwrap();
    }

    for sym in ["ACME", "BANK"] {
        let make_fy = |pe: &str| SecXbrlQuarterRecord {
            symbol: sym.into(),
            period_end: pe.into(),
            fiscal_period: "FY".into(),
            form: "10-K".into(),
            revenue_usd: Some(1_000_000_000.0),
            operating_income_usd: Some(200_000_000.0),
            da_usd: Some(50_000_000.0),
            net_income_usd: Some(110_000_000.0),
            ocf_usd: Some(250_000_000.0),
            capex_usd: Some(60_000_000.0),
            cash_st_inv_usd: Some(300_000_000.0),
            total_debt_usd: Some(500_000_000.0),
            short_term_debt_usd: Some(50_000_000.0),
            equity_usd: Some(900_000_000.0),
            diluted_shares: Some(100_000_000.0),
            total_assets_usd: Some(2_000_000_000.0),
            sbc_usd: Some(30_000_000.0),
            interest_expense_usd: Some(20_000_000.0),
            dividends_paid_usd: Some(10_000_000.0),
            accession_no: Some(format!("0000{sym}-26-000002")),
            currency: Some("USD".into()),
            filed_date: Some("2026-02-15".into()),
            effective_filed_date: "2026-02-15".into(),
            updated_at: now_ts,
            ..Default::default()
        };
        db.upsert_sec_xbrl_quarters(&[make_fy("2024-12-31"), make_fy("2025-12-31")])
            .await
            .unwrap();
    }
    let reit_json = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/xbrl/reit/companyfacts.json"),
    )
    .unwrap();
    let reit_rows: Vec<SecXbrlQuarterRecord> = parse_xbrl_company_facts_json(&reit_json, "REIT")
        .unwrap()
        .into_iter()
        .map(|mut r| {
            r.updated_at = now_ts;
            r
        })
        .collect();
    db.upsert_sec_xbrl_quarters(&reit_rows).await.unwrap();

    db.upsert_filing_text_diffs(&[FilingTextDiffRecord {
        symbol: "ACME".into(),
        form: "10-K".into(),
        period_key: "FY2025".into(),
        item_code: "risk_factors".into(),
        accession_no: "0000123456-26-000010".into(),
        prev_accession: Some("0000123456-25-000010".into()),
        filing_date: "2026-02-20".into(),
        added_paragraphs: 2,
        removed_paragraphs: 1,
        jaccard_churn: Some(0.18),
        risk_keywords: Some("going concern".into()),
        excerpt: Some("Added risk factor.".into()),
        thesis_drift_excerpt: Some("Thesis drift.".into()),
        extraction_confidence: "full".into(),
        provenance_json: "{}".into(),
        updated_at: now_ts,
        ..Default::default()
    }])
    .await
    .unwrap();
    db.upsert_sec_acute_events(&[SecAcuteEventRecord {
        symbol: "ACME".into(),
        accession_no: "0000123456-26-000203".into(),
        event_kind: SecAcuteEventKind::Item203DirectFinancialObligation,
        form: "8-K".into(),
        item_code: Some("2.03".into()),
        filing_date: (today - Duration::days(2)).format("%Y-%m-%d").to_string(),
        details: crowd_vs_cash::db::repo::AcuteEventDetails {
            obligation_principal_usd: Some(150_000_000.0),
            obligation_distress_indicator: Some(true),
            ..Default::default()
        },
        updated_at: now_ts,
        ..Default::default()
    }])
    .await
    .unwrap();
    db.upsert_text_evidence(&[
        TextEvidenceRecord {
            id: "news1".into(),
            symbol: "ACME".into(),
            source: "google_news".into(),
            published_at: now_ts - 3600,
            title_or_text: "Acme Corp updates guidance - Outlet1".into(),
            url: None,
        },
        TextEvidenceRecord {
            id: "bank-n-1".into(),
            symbol: "BANK".into(),
            source: "google_news".into(),
            published_at: now_ts - 35 * 86_400,
            title_or_text: "First Bank Corp reports steady regional deposits - OutletA".into(),
            url: None,
        },
        TextEvidenceRecord {
            id: "bank-n-2".into(),
            symbol: "BANK".into(),
            source: "google_news".into(),
            published_at: now_ts - 3_600,
            title_or_text: "First Bank Corp declares quarterly dividend - OutletB".into(),
            url: None,
        },
    ])
    .await
    .unwrap();
    db.upsert_macro_series_observations(&[
        MacroSeriesObservationRecord {
            series_id: "BAMLH0A0HYM2".into(),
            observation_date: (today - Duration::days(30)).format("%Y-%m-%d").to_string(),
            value: 3.00,
            fetched_at: now_ts,
        },
        MacroSeriesObservationRecord {
            series_id: "BAMLH0A0HYM2".into(),
            observation_date: today.format("%Y-%m-%d").to_string(),
            value: 3.25,
            fetched_at: now_ts,
        },
    ])
    .await
    .unwrap();
    db.upsert_cftc_cot_reports(&[
        CftcCotRecord {
            contract_code: "13874A".into(),
            report_date: (today - Duration::days(32)).format("%Y-%m-%d").to_string(),
            market_name: "E-MINI S&P 500".into(),
            open_interest: 2_000_000.0,
            noncomm_long: 380_000.0,
            noncomm_short: 360_000.0,
            noncomm_net: 20_000.0,
            updated_at: now_ts,
            ..Default::default()
        },
        CftcCotRecord {
            contract_code: "13874A".into(),
            report_date: (today - Duration::days(4)).format("%Y-%m-%d").to_string(),
            market_name: "E-MINI S&P 500".into(),
            open_interest: 2_000_000.0,
            noncomm_long: 400_000.0,
            noncomm_short: 350_000.0,
            noncomm_net: 50_000.0,
            updated_at: now_ts,
            ..Default::default()
        },
    ])
    .await
    .unwrap();

    // Case 1: ACME summary + get_filing_diff
    let acme: Value = serde_json::from_str(
        &invoke_get_dossier_for_test(svc.clone(), "ACME", Some("summary"), None)
            .await
            .content[0]
            .as_text()
            .unwrap()
            .text,
    )
    .unwrap();
    assert!(acme["allowed_verdicts"].is_array());
    assert!(acme["quant_prior_verdict"].is_string());
    assert!(acme["downgrade_triggers"].is_array());
    assert!(acme["falsification_anchors"].is_array());
    let acme_val: Value = serde_json::from_str(
        &invoke_get_dossier_for_test(svc.clone(), "ACME", Some("valuation"), None)
            .await
            .content[0]
            .as_text()
            .unwrap()
            .text,
    )
    .unwrap();
    assert_eq!(
        acme_val["falsification_anchors"], acme["falsification_anchors"],
        "falsification_anchors must be invariant across dossier sections"
    );
    let acme_anchors = acme_val["falsification_anchors"].as_array().unwrap();
    assert!(
        acme_anchors
            .iter()
            .any(|v| v.as_str() == Some("sbc_adj_fcf_ttm_usd<=0")),
        "missing sbc_adj_fcf_ttm_usd<=0 anchor: {acme_anchors:?}"
    );
    assert!(
        acme_anchors
            .iter()
            .any(|v| v.as_str() == Some("refinancing_tier=stressed")),
        "missing refinancing_tier=stressed anchor: {acme_anchors:?}"
    );
    assert!(acme["edgar_url_base"].is_string());
    assert!(acme.get("recommended_verdict").is_none());
    let fdiff: Value = serde_json::from_str(
        &invoke_get_filing_diff_for_test(svc.clone(), "ACME", None, Some(5), None)
            .await
            .content[0]
            .as_text()
            .unwrap()
            .text,
    )
    .unwrap();
    assert!(fdiff["diffs"][0]["modal_hardening_count"].is_number());
    assert!(fdiff["diffs"][0]["prev_accession"].is_string());
    assert!(fdiff["diffs"][0].get("edgar_url").is_none());

    // Case 2: BANK & REIT summary (healthy BANK omits active_warnings; REIT has reit_ffo_proxy_usd)
    let bank: Value = serde_json::from_str(
        &invoke_get_dossier_for_test(svc.clone(), "BANK", Some("summary"), None)
            .await
            .content[0]
            .as_text()
            .unwrap()
            .text,
    )
    .unwrap();
    assert!(bank.get("active_warnings").is_none());
    assert!(!bank["not_applicable"].as_array().unwrap().is_empty());
    let reit: Value = serde_json::from_str(
        &invoke_get_dossier_for_test(svc.clone(), "REIT", Some("summary"), None)
            .await
            .content[0]
            .as_text()
            .unwrap()
            .text,
    )
    .unwrap();
    assert!(reit["forensics"]["reit_ffo_proxy_usd"].is_number());
    let reit_na = reit["not_applicable"].as_array().unwrap();
    assert_eq!(
        reit_na.len(),
        1,
        "REIT not_applicable should merge into a single group: {reit_na:?}"
    );
    assert_eq!(reit_na[0]["reason"], "reit");
    assert!(
        reit_na[0]["metrics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m.as_str() == Some("expectations")),
        "REIT expectations should merge under reason='reit': {reit_na:?}"
    );

    // Case 3: MISS (isError=true -> allow_stale=true)
    let miss_err = invoke_get_dossier_for_test(svc.clone(), "MISS", None, Some(false)).await;
    assert_eq!(miss_err.is_error, Some(true));
    let miss_err_v: Value =
        serde_json::from_str(&miss_err.content[0].as_text().unwrap().text).unwrap();
    assert_eq!(miss_err_v["code"], "cache_missing");
    assert!(miss_err_v["retry_with"].is_object());
    let miss_stale: Value = serde_json::from_str(
        &invoke_get_dossier_for_test(svc.clone(), "MISS", None, Some(true))
            .await
            .content[0]
            .as_text()
            .unwrap()
            .text,
    )
    .unwrap();
    assert_eq!(miss_stale["issuer_class"], "unknown_uncached");
    assert_eq!(miss_stale["triage_bucket"], "uncached_sync_required");
    assert!(miss_stale["active_warnings"].is_array());

    // Case 4: Macro 30d
    let mac: Value = serde_json::from_str(
        &invoke_get_macro_regime_for_test(svc, Some("summary"), Some("30d"), None)
            .await
            .content[0]
            .as_text()
            .unwrap()
            .text,
    )
    .unwrap();
    assert!(mac["allowed_verdicts"].is_array());
    assert!(mac["quant_prior_regime"].is_string());
    assert_eq!(
        mac["fred_series"]["columns"],
        serde_json::json!([
            "id", "obs_date", "val", "unit", "chg_4w", "pctl_52w", "band"
        ])
    );
    assert!(mac["historical_diff"]["fred_changes"]["columns"].is_array());
    assert!(mac["historical_diff"]["cot_changes"]["columns"].is_array());
    assert!(mac["synthesis"].get("banner_lines").is_none());
}
