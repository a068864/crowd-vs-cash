#![expect(
    clippy::too_many_lines,
    reason = "integration test fixtures and scenario assertions exceed production line budget"
)]

use std::fmt::Write as _;
use std::path::Path;
use std::time::Instant;

use chrono::{Duration, Utc};
use crowd_vs_cash::config::AppConfig;
use crowd_vs_cash::db::Db;
use crowd_vs_cash::db::repo::{
    AnalystRecommendationRecord, CompanyValuationRecord, EarningsRecord, EpsEstimateSnapshotRecord,
    InsiderTxRecord, MacroSeriesObservationRecord, MarketQuoteRecord, RetailChatterRecord,
    TextEvidenceRecord, TickerMetadata,
};
use crowd_vs_cash::sources::edgar::{html_to_clean_lines, parse_xbrl_company_facts_json};
use crowd_vs_cash::sources::polymarket::{MarketSignals, PredictionMarketCandidate};
use crowd_vs_cash::stats::{
    ANNUAL_REPORT_SECTIONS, FilingText, ForensicsInput, IssuerClass, compute_filing_text_diffs,
    compute_finra_short_stats, compute_forensics, compute_hy_ig_spread_series,
    compute_insider_stats, compute_net_liquidity_series, compute_news_velocity_stats,
    merge_cross_venue_macro_markets,
};

fn bench_sync<F: FnMut()>(name: &str, mut f: F) {
    for _ in 0..2 {
        f();
    }
    let mut times_us = Vec::with_capacity(9);
    for _ in 0..9 {
        let t0 = Instant::now();
        f();
        times_us.push(t0.elapsed().as_secs_f64() * 1_000_000.0);
    }
    times_us.sort_by(|a, b| a.total_cmp(b));
    let median = times_us[times_us.len() / 2];
    let min = times_us[0];
    let max = times_us[times_us.len() - 1];
    println!(
        "BENCH | {name:<32} | median={median:10.1} us | min={min:10.1} us | max={max:10.1} us"
    );
}

fn build_large_xbrl_5mb(base_json: &str) -> String {
    let mut out = String::with_capacity(5_500_000);
    // Insert 950 extraneous concepts inside facts.us-gaap right before "Revenues" or at the start of us-gaap.
    let idx = base_json
        .find("\"us-gaap\"")
        .expect("us-gaap key in fixture");
    let brace = base_json[idx..].find('{').expect("us-gaap object brace");
    let split = idx + brace + 1;
    out.push_str(&base_json[..split]);
    for c in 0..950 {
        let _ = write!(
            out,
            "\"UnrelatedGaapConcept{c:04}\":{{\"label\":\"Unused {c}\",\"units\":{{\"USD\":["
        );
        for y in 2016..2026 {
            for q in 1..=4 {
                if y > 2016 || q > 1 {
                    out.push(',');
                }
                let m = q * 3;
                let _ = write!(
                    out,
                    "{{\"start\":\"{y}-01-01\",\"end\":\"{y}-{m:02}-28\",\"val\":{val},\"accn\":\"0000123456-{yr:02}-{q:06}\",\"fy\":{y},\"fp\":\"Q{q}\",\"form\":\"10-Q\",\"filed\":\"{y}-{m:02}-29\"}}",
                    val = 1_000_000 + c * 100 + y + q,
                    yr = y % 100
                );
            }
        }
        out.push_str("]}},");
    }
    out.push_str(&base_json[split..]);
    out
}

fn build_synthetic_10k_html(variant: usize) -> String {
    let mut html = String::with_capacity(1_500_000);
    html.push_str("<html><head><title>Form 10-K</title><style>.x{color:#000;}</style><script>var a=1;</script></head><body>");
    html.push_str(
        "<ix:header><ix:hidden><ix:nonNumeric>hidden</ix:nonNumeric></ix:hidden></ix:header>",
    );
    html.push_str("<p>Item 1A. Risk Factors</p>");
    for i in 0..1500 {
        let kw = if variant == 1 && i == 42 {
            " This includes a new material weakness and cybersecurity incident disclosure."
        } else {
            ""
        };
        let _ = write!(
            html,
            "<p>Paragraph {i}: Our business faces competition &amp; supply chain risks &mdash; revenue and operating margins may fluctuate across fiscal quarters.{kw}</p>"
        );
    }
    html.push_str("<p>Item 7. Management's Discussion and Analysis</p>");
    for i in 0..1000 {
        let _ = write!(
            html,
            "<div>Operating cash flow &amp; capital expenditure discussion line {i} &#8212; liquidity remained stable across domestic and international segments.</div>"
        );
    }
    html.push_str("<p>Signatures</p></body></html>");
    html
}

#[test]
#[ignore = "benchmark; run explicitly with --ignored"]
fn run_hot_path_benchmarks() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let fixture_names = [
        "bank",
        "industrial",
        "reit",
        "retailer_leases",
        "saas_high_sbc",
    ];
    let fixture_bodies: Vec<(String, String)> = fixture_names
        .iter()
        .map(|name| {
            let p = manifest_dir
                .join("tests/fixtures/xbrl")
                .join(name)
                .join("companyfacts.json");
            ((*name).to_string(), std::fs::read_to_string(p).unwrap())
        })
        .collect();

    bench_sync("b1_xbrl_fixtures_all5", || {
        for (name, body) in &fixture_bodies {
            let rows = parse_xbrl_company_facts_json(body, name).unwrap();
            std::hint::black_box(rows);
        }
    });

    let large_5mb = build_large_xbrl_5mb(&fixture_bodies[4].1);
    println!("INFO  | b1_xbrl_large_5mb_bytes = {}", large_5mb.len());
    bench_sync("b1_xbrl_large_5mb", || {
        let rows = parse_xbrl_company_facts_json(&large_5mb, "SAAS").unwrap();
        std::hint::black_box(rows);
    });

    let html_prev = build_synthetic_10k_html(0);
    let html_curr = build_synthetic_10k_html(1);
    println!("INFO  | b2_html_bytes = {}", html_curr.len());
    bench_sync("b2_html_to_clean_lines", || {
        let lines = html_to_clean_lines(&html_curr);
        std::hint::black_box(lines);
    });

    let prev_ft = FilingText {
        accession_no: "0001-25-000001".into(),
        filing_date: "2025-02-15".into(),
        report_date: None,
        lines: html_to_clean_lines(&html_prev),
    };
    let curr_ft = FilingText {
        accession_no: "0001-26-000001".into(),
        filing_date: "2026-02-15".into(),
        report_date: None,
        lines: html_to_clean_lines(&html_curr),
    };
    bench_sync("b2_compute_filing_text_diffs", || {
        let diffs = compute_filing_text_diffs(
            "ACME",
            "10-K",
            ANNUAL_REPORT_SECTIONS,
            &curr_ft,
            Some(&prev_ft),
        );
        std::hint::black_box(diffs);
    });

    // B3: Stats hot paths
    let mut xbrl_rows = parse_xbrl_company_facts_json(&fixture_bodies[1].1, "IND").unwrap();
    for r in &mut xbrl_rows {
        r.fact_provenance_json = Some(
            r#"{"revenue":{"accession_no":"0001-25-1","form":"10-K","filed":"2025-02-15","concept":"us-gaap:Revenues"},"ocf":{"accession_no":"0001-25-1","form":"10-K","filed":"2025-02-15","concept":"us-gaap:NetCashProvidedByUsedInOperatingActivities"},"capex":{"accession_no":"0001-25-1","form":"10-K","filed":"2025-02-15","concept":"us-gaap:PaymentsToAcquirePropertyPlantAndEquipment"},"sbc":{"accession_no":"0001-25-1","form":"10-K","filed":"2025-02-15","concept":"us-gaap:ShareBasedCompensation"},"net_income":{"accession_no":"0001-25-1","form":"10-K","filed":"2025-02-15","concept":"us-gaap:NetIncomeLoss"},"operating_income":{"accession_no":"0001-25-1","form":"10-K","filed":"2025-02-15","concept":"us-gaap:OperatingIncomeLoss"},"total_assets":{"accession_no":"0001-25-1","form":"10-K","filed":"2025-02-15","concept":"us-gaap:Assets"}}"#
                .to_string(),
        );
    }
    bench_sync("b3_compute_forensics", || {
        let res = compute_forensics(ForensicsInput {
            rows: &xbrl_rows,
            issuer: IssuerClass::GeneralCorporate,
            cik: Some("0000123456"),
            ..Default::default()
        });
        std::hint::black_box(res);
    });

    let today = Utc::now().date_naive();
    let now_ts = Utc::now().timestamp();
    let txs: Vec<InsiderTxRecord> = (0..200)
        .map(|i| {
            let d = (today - Duration::days((i % 85) as i64))
                .format("%Y-%m-%d")
                .to_string();
            InsiderTxRecord {
                accession_no: format!("0001-26-{i:06}"),
                line_idx: 0,
                symbol: "ACME".into(),
                filing_date: d.clone(),
                trade_date: d,
                insider_name: format!("INSIDER {}", i % 12),
                insider_title: if i % 3 == 0 {
                    "CEO".into()
                } else {
                    "Director".into()
                },
                tx_code: if i % 4 == 0 { "P".into() } else { "S".into() },
                shares: 1000.0 + i as f64,
                price: 100.0,
                usd_value: 100_000.0 + (i as f64) * 500.0,
                is_10b5_1: i % 2 == 0,
                is_corporate_insider: true,
                is_ten_pct_owner: false,
                ownership_type: "D".into(),
                nature_of_ownership: None,
                post_tx_shares: Some(50_000.0),
                rpt_owner_cik: Some(format!("000{i:04}")),
                is_amendment: false,
                pre_tx_shares: Some(49_000.0),
                is_plan_flagged: i % 2 == 0,
                is_footnote_10b5_1: false,
                is_tax_withholding: false,
                ..Default::default()
            }
        })
        .collect();
    bench_sync("b3_compute_insider_stats_200", || {
        let res = compute_insider_stats(&txs, true, 60);
        std::hint::black_box(res);
    });

    let finra_daily: Vec<crowd_vs_cash::db::repo::DailyMetricRow> = (0..252)
        .map(|i| crowd_vs_cash::db::repo::DailyMetricRow {
            symbol: "ACME".into(),
            trade_date: (today - Duration::days(252 - i))
                .format("%Y-%m-%d")
                .to_string(),
            wiki_views: None,
            finra_short_vol: Some(450_000.0 + (i as f64) * 100.0),
            finra_total_vol: Some(1_000_000.0),
            finra_short_ratio: Some(0.45 + ((i % 20) as f64) * 0.01),
            updated_at: now_ts,
        })
        .collect();
    bench_sync("b3_compute_finra_short_252d", || {
        let res = compute_finra_short_stats(&finra_daily);
        std::hint::black_box(res);
    });

    let news_rows: Vec<TextEvidenceRecord> = (0..300)
        .map(|i| TextEvidenceRecord {
            id: format!("ev{i:04}"),
            symbol: "ACME".into(),
            source: "google_news".into(),
            published_at: now_ts - (i as i64) * 25_000,
            title_or_text: format!(
                "Acme Corp reports quarter {} demand shift and guidance update {} - Publisher{}",
                i % 15,
                i,
                i % 7
            ),
            url: Some(format!("https://example.com/a/{}", i % 100)),
        })
        .collect();
    bench_sync("b3_compute_news_vel_300", || {
        let res = compute_news_velocity_stats(
            &news_rows,
            "google_news",
            "ACME",
            "Acme Corp",
            &[],
            now_ts,
            Some(now_ts - 89 * 86_400),
        );
        std::hint::black_box(res);
    });

    let make_fred = |id: &str, base: f64| -> Vec<MacroSeriesObservationRecord> {
        (0..1200)
            .map(|i| MacroSeriesObservationRecord {
                series_id: id.into(),
                observation_date: (today - Duration::days(1200 - i))
                    .format("%Y-%m-%d")
                    .to_string(),
                value: base + (i as f64) * 0.01,
                fetched_at: now_ts,
            })
            .collect()
    };
    let walcl = make_fred("WALCL", 7000.0);
    let wtregen = make_fred("WTREGEN", 500.0);
    let rrp = make_fred("RRPONTSYD", 300.0);
    let hy = make_fred("BAMLH0A0HYM2", 3.5);
    let ig = make_fred("BAMLC0A0CM", 1.1);
    bench_sync("b3_macro_derived_1200d", || {
        let a = compute_net_liquidity_series(&walcl, &wtregen, &rrp);
        let b = compute_hy_ig_spread_series(&hy, &ig);
        std::hint::black_box((a, b));
    });

    let mk_cand = |venue: &str, i: usize| PredictionMarketCandidate {
        venue: venue.into(),
        external_id: format!("{venue}-{i}"),
        title: format!(
            "Will Fed cut interest rates by 25 bps at meeting {} in 2027?",
            i % 10
        ),
        yes_prob: Some(0.55),
        volume_usd: Some(500_000.0),
        end_date: Some("2027-06-30T00:00:00Z".into()),
        url: None,
        matched_query: Some("Rates".into()),
        signals: MarketSignals::default(),
        sibling_count: 1,
    };
    let poly_cands: Vec<_> = (0..50).map(|i| mk_cand("polymarket", i)).collect();
    let kalshi_cands: Vec<_> = (0..50).map(|i| mk_cand("kalshi", i)).collect();
    bench_sync("b3_merge_cross_venue_50x50", || {
        let m = merge_cross_venue_macro_markets(&poly_cands, &kalshi_cands);
        std::hint::black_box(m);
    });

    // B4: Temp file-backed WAL SQLite DB + service benchmarks
    let rt = tokio::runtime::Runtime::new().unwrap();
    let tmp_dir = std::env::temp_dir().join(format!(
        "cvc_perf_{}_{}",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let db_path = tmp_dir.join("bench.db");

    rt.block_on(async {
        let db = Db::open(&db_path).await.unwrap();
        let cfg = AppConfig {
            db_path: db_path.clone(),
            finnhub_api_key: Some("bench".into()),
            fred_api_key: Some("bench".into()),
            ..AppConfig::default()
        };
        let svc = crowd_vs_cash::service::CvcService::from_parts(
            cfg,
            db.clone(),
            crowd_vs_cash::sources::SourceClients::new(&AppConfig::default()).unwrap(),
        );

        let mut xbrl_batch = Vec::new();
        let mut chatter_batch = Vec::new();
        let mut finra_batch = Vec::new();
        let mut evidence_batch = Vec::new();
        for t in 0..20 {
            let sym = format!("T{t:02}");
            db.watch_ticker(
                &TickerMetadata {
                    symbol: sym.clone(),
                    name: format!("Ticker {t} Corp"),
                    cik: Some(format!("{t:010}")),
                    wiki_slug: Some(format!("Ticker_{t}")),
                    added_at: now_ts,
                },
                "2026-12-01T00:00:00Z",
            )
            .await
            .unwrap();
            let wiki_pts: Vec<(String, i64)> = (0..40)
                .map(|i| {
                    (
                        (today - Duration::days(40 - i))
                            .format("%Y-%m-%d")
                            .to_string(),
                        1000 + i * 20,
                    )
                })
                .collect();
            db.upsert_wiki_views(&sym, &wiki_pts).await.unwrap();
            for i in 0..35 {
                let d = (today - Duration::days(35 - i))
                    .format("%Y-%m-%d")
                    .to_string();
                finra_batch.push((sym.clone(), d.clone(), 450.0, 1000.0, 0.45));
                chatter_batch.push(RetailChatterRecord {
                    symbol: sym.clone(),
                    trade_date: d,
                    source: "apewisdom".into(),
                    rank: Some(25),
                    rank_24h_ago: Some(30),
                    mentions_24h: Some(80),
                    mentions_24h_ago: Some(60),
                    upvotes_24h: Some(150),
                    updated_at: now_ts,
                });
            }
            for q in &xbrl_rows {
                let mut r = q.clone();
                r.symbol = sym.clone();
                xbrl_batch.push(r);
            }
            db.upsert_market_quote(&MarketQuoteRecord {
                symbol: sym.clone(),
                source: "finnhub".into(),
                price: 100.0,
                change: Some(1.0),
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
            db.upsert_company_valuation(&CompanyValuationRecord {
                symbol: sym.clone(),
                source: "finnhub".into(),
                currency: Some("USD".into()),
                finnhub_industry: None,
                market_cap_usd: Some(5_000_000_000.0),
                shares_outstanding: Some(50_000_000.0),
                pe_ttm: Some(20.0),
                forward_pe: Some(18.0),
                pb_annual: Some(3.0),
                equity_p_fcf_ttm: Some(22.0),
                ev_to_ebitda_ttm: Some(12.0),
                operating_margin_ttm_pct: Some(18.0),
                week_52_high: None,
                week_52_low: None,
                series_json: None,
                updated_at: now_ts,
            })
            .await
            .unwrap();
            db.upsert_analyst_recommendations(&[AnalystRecommendationRecord {
                symbol: sym.clone(),
                period: "2026-11-01".into(),
                strong_buy: 3,
                buy: 4,
                hold: 3,
                sell: 0,
                strong_sell: 0,
                updated_at: now_ts,
            }])
            .await
            .unwrap();
            db.upsert_earnings_records(&[EarningsRecord {
                symbol: sym.clone(),
                period: "2026-09-30".into(),
                record_type: "surprise".into(),
                quarter: Some(3),
                year: Some(2026),
                actual_eps: Some(1.0),
                estimate_eps: Some(0.9),
                surprise: Some(0.1),
                surprise_pct: Some(11.1),
                revenue_estimate: None,
                revenue_actual: None,
                hour: None,
                updated_at: now_ts,
            }])
            .await
            .unwrap();
            db.upsert_eps_estimate_snapshots(&[EpsEstimateSnapshotRecord {
                symbol: sym.clone(),
                target_period: "2026-12-31".into(),
                captured_date: today.format("%Y-%m-%d").to_string(),
                eps_estimate: 1.2,
                revenue_est: None,
            }])
            .await
            .unwrap();
            for n in 0..10 {
                evidence_batch.push(TextEvidenceRecord {
                    id: format!("{sym}-ev-{n}"),
                    symbol: sym.clone(),
                    source: "google_news".into(),
                    published_at: now_ts - n * 3_600,
                    title_or_text: format!("Ticker {t} Corp news item {n} - Reuters"),
                    url: Some(format!("https://example.com/{sym}/{n}")),
                });
            }
            let link = db
                .upsert_event_link(
                    &sym,
                    "kalshi",
                    &format!("KX{sym}"),
                    "Macro market",
                    "macro",
                    None,
                )
                .await
                .unwrap();
            db.insert_prediction_snapshot(
                link.id,
                now_ts - 3_600,
                0.55,
                Some(50_000.0),
                Some(0.02),
            )
            .await
            .unwrap();
        }
        db.upsert_finra_short_rows(&finra_batch).await.unwrap();
        db.upsert_retail_chatter_daily(&chatter_batch)
            .await
            .unwrap();
        db.upsert_sec_xbrl_quarters(&xbrl_batch).await.unwrap();
        db.upsert_text_evidence(&evidence_batch).await.unwrap();
        db.upsert_macro_series_observations(&hy).await.unwrap();
        db.upsert_macro_series_observations(&ig).await.unwrap();

        // Populate a snapshot for each ticker so watchlist_diff works too.
        let t0_rec = db.get_ticker("T00").await.unwrap().unwrap();
        for t in 0..20 {
            let sym = format!("T{t:02}");
            let rec = db.get_ticker(&sym).await.unwrap().unwrap();
            let _ = svc.build_ticker_dossier(&rec, false, vec![]).await.unwrap();
        }

        let mut times = Vec::new();

        // b4_analyze_ticker_cached
        for _ in 0..2 {
            let d = svc
                .build_ticker_dossier(&t0_rec, false, vec![])
                .await
                .unwrap();
            std::hint::black_box(d);
        }
        times.clear();
        for _ in 0..9 {
            let start = Instant::now();
            let d = svc
                .build_ticker_dossier(&t0_rec, false, vec![])
                .await
                .unwrap();
            std::hint::black_box(d);
            times.push(start.elapsed().as_secs_f64() * 1_000_000.0);
        }
        times.sort_by(|a, b| a.total_cmp(b));
        println!(
            "BENCH | {:<32} | median={:10.1} us | min={:10.1} us | max={:10.1} us",
            "b4_build_dossier_cached", times[4], times[0], times[8]
        );

        // b4_scan_watchlist_20
        for _ in 0..2 {
            let s = svc.scan_watchlist("flag_count", 25).await.unwrap();
            std::hint::black_box(s);
        }
        times.clear();
        for _ in 0..9 {
            let start = Instant::now();
            let s = svc.scan_watchlist("flag_count", 25).await.unwrap();
            std::hint::black_box(s);
            times.push(start.elapsed().as_secs_f64() * 1_000_000.0);
        }
        times.sort_by(|a, b| a.total_cmp(b));
        println!(
            "BENCH | {:<32} | median={:10.1} us | min={:10.1} us | max={:10.1} us",
            "b4_scan_watchlist_20", times[4], times[0], times[8]
        );

        // b4_watchlist_diff_20
        for _ in 0..2 {
            let w = svc.get_watchlist_diff(None).await.unwrap();
            std::hint::black_box(w);
        }
        times.clear();
        for _ in 0..9 {
            let start = Instant::now();
            let w = svc.get_watchlist_diff(None).await.unwrap();
            std::hint::black_box(w);
            times.push(start.elapsed().as_secs_f64() * 1_000_000.0);
        }
        times.sort_by(|a, b| a.total_cmp(b));
        println!(
            "BENCH | {:<32} | median={:10.1} us | min={:10.1} us | max={:10.1} us",
            "b4_watchlist_diff_20", times[4], times[0], times[8]
        );

        // b4_bulk_upsert_and_cache
        for _ in 0..2 {
            db.cache_put("bench:k", &large_5mb[..200_000], 3600)
                .await
                .unwrap();
            let c = db.cache_get("bench:k", false).await.unwrap();
            std::hint::black_box(c);
        }
        times.clear();
        for _ in 0..9 {
            let start = Instant::now();
            db.upsert_sec_xbrl_quarters(&xbrl_batch).await.unwrap();
            db.cache_put("bench:k", &large_5mb[..200_000], 3600)
                .await
                .unwrap();
            let c = db.cache_get("bench:k", false).await.unwrap();
            std::hint::black_box(c);
            times.push(start.elapsed().as_secs_f64() * 1_000_000.0);
        }
        times.sort_by(|a, b| a.total_cmp(b));
        println!(
            "BENCH | {:<32} | median={:10.1} us | min={:10.1} us | max={:10.1} us",
            "b4_bulk_upsert_and_cache", times[4], times[0], times[8]
        );
    });

    let _ = std::fs::remove_dir_all(&tmp_dir);
}
