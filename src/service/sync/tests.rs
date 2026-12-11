use std::time::Duration as StdDuration;

use chrono::{Duration, Utc};

use super::circuit::{CIRCUIT_COOLDOWN, CORE_CIRCUIT_COOLDOWN, SourceCircuitBreaker, SourceClass};
use super::normalize_unique_symbols;
use crate::config::AppConfig;
use crate::db::Db;
use crate::db::repo::{
    AnalystRecommendationRecord, CompanyValuationRecord, EarningsRecord, EpsEstimateSnapshotRecord,
    InsiderSyncMetaRecord, InsiderTxRecord, MarketQuoteRecord, TextEvidenceRecord, TickerMetadata,
};
use crate::error::{CvcError, SourceErrorRecord};
use crate::service::{CvcService, SourceFailureKind};
use crate::sources::SourceClients;
use crate::sources::edgar::Form4SyncData;
use crate::sources::finnhub::{EarningsCalendarData, FinnhubTickerData};
use crate::sources::finra::latest_expected_finra_trade_date;

#[tokio::test]
async fn persist_helpers_and_cached_sync_write_domain_tables() {
    let db = Db::open_in_memory().await.unwrap();
    let cfg = AppConfig::default();
    let svc = CvcService::from_parts(cfg.clone(), db.clone(), SourceClients::new(&cfg).unwrap());
    let now = Utc::now().timestamp();
    let today = Utc::now().format("%Y-%m-%d").to_string();

    db.upsert_cached_ticker(&TickerMetadata {
        symbol: "ACME".into(),
        name: "Acme Corp".into(),
        cik: Some("0000123456".into()),
        wiki_slug: Some("Acme_Corp".into()),
        added_at: now,
    })
    .await
    .unwrap();

    let form4 = Form4SyncData {
        cutoff_date: "2026-01-01".into(),
        transactions: vec![InsiderTxRecord {
            accession_no: "0000123456-26-000001".into(),
            line_idx: 0,
            symbol: "ACME".into(),
            filing_date: today.clone(),
            trade_date: today.clone(),
            insider_name: "JANE DOE".into(),
            insider_title: "CEO".into(),
            tx_code: "P".into(),
            shares: 100.0,
            price: 50.0,
            usd_value: 5_000.0,
            is_10b5_1: false,
            is_corporate_insider: true,
            is_ten_pct_owner: false,
            ownership_type: "D".into(),
            nature_of_ownership: None,
            post_tx_shares: Some(1_000.0),
            rpt_owner_cik: Some("0000999999".into()),
            is_amendment: false,
            pre_tx_shares: None,
            is_plan_flagged: false,
            is_footnote_10b5_1: false,
            is_tax_withholding: false,
            ..Default::default()
        }],
        sync_meta: InsiderSyncMetaRecord {
            symbol: "ACME".into(),
            skipped_non_issuer_filings: 2,
            truncated_by_fetch_cap: false,
            updated_at: now,
        },
        sic_code: None,
        material_filings: vec![TextEvidenceRecord {
            id: "sec_8k_1".into(),
            symbol: "ACME".into(),
            source: "sec_filing".into(),
            published_at: now,
            title_or_text: "8-K [2.02]: Beat estimates".into(),
            url: Some("https://www.sec.gov/8k.htm".into()),
        }],
        acute_events: Vec::new(),
    };
    svc.persist_form4_data("ACME", form4).await.unwrap();
    assert_eq!(
        db.get_insider_transactions("ACME", "2026-01-01")
            .await
            .unwrap()
            .len(),
        1
    );
    svc.persist_form4_data(
        "ACME",
        Form4SyncData {
            cutoff_date: "2026-01-01".into(),
            transactions: Vec::new(),
            sync_meta: InsiderSyncMetaRecord {
                symbol: "ACME".into(),
                skipped_non_issuer_filings: 2,
                truncated_by_fetch_cap: false,
                updated_at: now,
            },
            material_filings: Vec::new(),
            acute_events: Vec::new(),
            sic_code: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        db.get_insider_transactions("ACME", "2026-01-01")
            .await
            .unwrap()
            .len(),
        0,
        "empty Form 4 results must still remove stale rows from the filing window"
    );
    assert_eq!(
        db.get_insider_sync_meta("ACME")
            .await
            .unwrap()
            .unwrap()
            .skipped_non_issuer_filings,
        2
    );
    assert_eq!(
        db.get_recent_text_evidence("ACME", &["sec_filing"], 5)
            .await
            .unwrap()
            .len(),
        1
    );

    db.replace_upcoming_earnings_records(
        "ACME",
        &[EarningsRecord {
            symbol: "ACME".into(),
            period: "2099-01-01".into(),
            record_type: "upcoming".into(),
            quarter: Some(1),
            year: Some(2099),
            actual_eps: None,
            estimate_eps: Some(1.0),
            surprise: None,
            surprise_pct: None,
            revenue_estimate: None,
            revenue_actual: None,
            hour: None,
            updated_at: now,
        }],
    )
    .await
    .unwrap();

    let mut fh_errors = Vec::new();
    svc.persist_finnhub_data(
        FinnhubTickerData {
            quote: Some(MarketQuoteRecord {
                symbol: "ACME".into(),
                source: "finnhub".into(),
                price: 55.0,
                change: Some(2.0),
                change_pct: Some(3.8),
                high: Some(56.0),
                low: Some(53.0),
                open: Some(53.5),
                prev_close: Some(53.0),
                quote_ts: Some(now),
                updated_at: now,
            }),
            news: vec![TextEvidenceRecord {
                id: "fh_1".into(),
                symbol: "ACME".into(),
                source: "finnhub".into(),
                published_at: now,
                title_or_text: "[Reuters] Acme ships product".into(),
                url: Some("https://reuters.com/acme".into()),
            }],
            recommendations: vec![AnalystRecommendationRecord {
                symbol: "ACME".into(),
                period: "2026-12-01".into(),
                strong_buy: 5,
                buy: 5,
                hold: 2,
                sell: 0,
                strong_sell: 0,
                updated_at: now,
            }],
            earnings_surprises: vec![EarningsRecord {
                symbol: "ACME".into(),
                period: "2026-09-30".into(),
                record_type: "surprise".into(),
                quarter: Some(3),
                year: Some(2026),
                actual_eps: Some(1.2),
                estimate_eps: Some(1.1),
                surprise: Some(0.1),
                surprise_pct: Some(9.09),
                revenue_estimate: None,
                revenue_actual: None,
                hour: None,
                updated_at: now,
            }],
            earnings_calendar: Some(EarningsCalendarData {
                symbol: "ACME".into(),
                upcoming_records: vec![EarningsRecord {
                    symbol: "ACME".into(),
                    period: "2099-02-15".into(),
                    record_type: "upcoming".into(),
                    quarter: Some(1),
                    year: Some(2099),
                    actual_eps: None,
                    estimate_eps: Some(1.3),
                    surprise: None,
                    surprise_pct: None,
                    revenue_estimate: Some(1_000_000.0),
                    revenue_actual: None,
                    hour: Some("amc".into()),
                    updated_at: now,
                }],
                eps_snapshots: vec![EpsEstimateSnapshotRecord {
                    symbol: "ACME".into(),
                    target_period: "2099Q1".into(),
                    captured_date: today.clone(),
                    eps_estimate: 1.3,
                    revenue_est: Some(1_000_000.0),
                }],
            }),
            profile2: Some(CompanyValuationRecord {
                symbol: "ACME".into(),
                source: "finnhub".into(),
                currency: Some("USD".into()),
                finnhub_industry: Some("Technology".into()),
                market_cap_usd: Some(5_000_000_000.0),
                shares_outstanding: Some(100_000_000.0),
                pe_ttm: None,
                forward_pe: None,
                pb_annual: None,
                equity_p_fcf_ttm: None,
                ev_to_ebitda_ttm: None,
                operating_margin_ttm_pct: None,
                week_52_high: None,
                week_52_low: None,
                series_json: None,
                updated_at: now,
            }),
            basic_financials: Some(CompanyValuationRecord {
                symbol: "ACME".into(),
                source: "finnhub".into(),
                currency: None,
                finnhub_industry: None,
                market_cap_usd: None,
                shares_outstanding: None,
                pe_ttm: Some(22.5),
                forward_pe: Some(19.0),
                pb_annual: Some(4.0),
                equity_p_fcf_ttm: Some(25.0),
                ev_to_ebitda_ttm: Some(14.0),
                operating_margin_ttm_pct: Some(20.0),
                week_52_high: Some(60.0),
                week_52_low: Some(35.0),
                series_json: None,
                updated_at: now,
            }),
            errors: vec![SourceErrorRecord::new("finnhub_note", "nonfatal")],
        },
        &mut fh_errors,
    )
    .await;
    assert_eq!(fh_errors.len(), 1);
    assert_eq!(
        db.get_market_quote("ACME").await.unwrap().unwrap().price,
        55.0
    );

    let anchor = latest_expected_finra_trade_date(Utc::now());
    for offset in 0..95_i64 {
        let day = anchor - Duration::days(offset);
        let ymd_compact = day.format("%Y%m%d").to_string();
        let cache_key = format!("finra:cnms:{ymd_compact}");
        let body = if offset == 0 {
            format!(
                "Date|Symbol|ShortVolume|ShortExemptVolume|TotalVolume|Market\n{ymd_compact}|ACME|400|0|1000|Q\n"
            )
        } else {
            "__HOLIDAY__".to_string()
        };
        db.cache_put(&cache_key, &body, 3600).await.unwrap();
    }
    svc.sync_and_persist_finra(&["ACME".into()], false)
        .await
        .unwrap();
    let daily = db.get_daily_metrics("ACME", "2000-01-01").await.unwrap();
    assert_eq!(daily.len(), 1);
    assert_eq!(daily[0].finra_short_vol, Some(400.0));
}

#[tokio::test]
async fn run_source_task_enforces_deadline_and_recovers_after_circuit_cooldown() {
    let db = Db::open_in_memory().await.unwrap();
    let cfg = AppConfig {
        core_timeout_ms: Some(25),
        crowd_timeout_ms: Some(200),
        ..Default::default()
    };
    let svc = CvcService::from_parts(cfg.clone(), db, SourceClients::new(&cfg).unwrap());

    let (slow, fast) = tokio::join!(
        svc.run_source_task("edgar", "NVDA", SourceClass::Core, async {
            tokio::time::sleep(StdDuration::from_millis(200)).await;
            Ok::<usize, CvcError>(1)
        }),
        svc.run_source_task("yahoo", "NVDA", SourceClass::NonCoreCrowd, async {
            Ok::<usize, CvcError>(42)
        }),
    );
    let err = slow.unwrap_err().to_string();
    assert!(err.contains("edgar") && err.contains("NVDA"), "{err}");
    assert_eq!(fast.unwrap(), 42);

    // Deterministic half-open recovery after cooldown without sleeping 300s
    let cb = SourceCircuitBreaker::default();
    let t0 = std::time::Instant::now();
    cb.record_failure_at("apewisdom", t0);
    assert!(!cb.is_open_at("apewisdom", SourceClass::NonCoreCrowd, t0));
    cb.record_failure_at("apewisdom", t0);
    assert!(cb.is_open_at("apewisdom", SourceClass::NonCoreCrowd, t0));
    // Short-circuited failure inside cooldown must not extend opened_at
    cb.record_failure_at(
        "apewisdom",
        t0 + CIRCUIT_COOLDOWN.saturating_sub(StdDuration::from_secs(10)),
    );
    assert!(cb.is_open_at(
        "apewisdom",
        SourceClass::NonCoreCrowd,
        t0 + CIRCUIT_COOLDOWN.saturating_sub(StdDuration::from_secs(1)),
    ));
    // Once cooldown elapses, half-open probe is permitted and success resets state
    assert!(!cb.is_open_at(
        "apewisdom",
        SourceClass::NonCoreCrowd,
        t0 + CIRCUIT_COOLDOWN,
    ));
    cb.record_success("apewisdom");
    assert!(!cb.is_open_at("apewisdom", SourceClass::NonCoreCrowd, t0));
}

#[tokio::test]
async fn circuit_breaker_opens_for_non_core_crowd_and_preserves_last_good_sync() {
    let db = Db::open_in_memory().await.unwrap();
    let cfg = AppConfig {
        crowd_timeout_ms: Some(30),
        ..Default::default()
    };
    let svc = CvcService::from_parts(cfg.clone(), db.clone(), SourceClients::new(&cfg).unwrap());

    // 1. Clean success seeds last_good_sync_utc
    let ok = svc
        .run_source_task("apewisdom", "NVDA", SourceClass::NonCoreCrowd, async {
            Ok::<usize, CvcError>(7)
        })
        .await;
    assert_eq!(ok.unwrap(), 7);

    // 2. Two HTTP 500 failures trip the non-core circuit breaker while preserving last_good_sync_utc
    for _ in 0..2 {
        let _ = svc
            .run_source_task("apewisdom", "NVDA", SourceClass::NonCoreCrowd, async {
                Err::<usize, CvcError>(CvcError::source("apewisdom", "HTTP 500: backend error"))
            })
            .await;
    }

    // 3. Third invocation short-circuits with CircuitOpen without invoking closure
    let third = svc
        .run_source_task::<usize, _>("apewisdom", "NVDA", SourceClass::NonCoreCrowd, async {
            panic!("circuit should have prevented execution")
        })
        .await;
    assert!(third.is_err());

    let degraded = db
        .with_conn(|conn| crate::db::repo::list_degraded_sources_conn(conn, Some("NVDA")))
        .await
        .unwrap();
    assert_eq!(degraded.len(), 1);
    assert_eq!(degraded[0].source_name, "apewisdom");
    assert_eq!(degraded[0].failure_kind, SourceFailureKind::CircuitOpen);
    assert!(degraded[0].last_good_sync_utc.is_some());

    // 4. Core sources never trip open even after repeated errors
    for _ in 0..3 {
        let _ = svc
            .run_source_task("edgar_xbrl", "NVDA", SourceClass::Core, async {
                Err::<usize, CvcError>(CvcError::source("edgar_xbrl", "HTTP 503"))
            })
            .await;
    }
    let core_recovery = svc
        .run_source_task("edgar_xbrl", "NVDA", SourceClass::Core, async {
            Ok::<usize, CvcError>(99)
        })
        .await;
    assert_eq!(core_recovery.unwrap(), 99);
}

#[tokio::test]
async fn core_circuit_breaker_opens_on_repeated_timeouts_or_403_and_recovers() {
    // 1. Deterministic threshold (3) & cooldown recovery without sleeping 120s
    let cb = SourceCircuitBreaker::default();
    let t0 = std::time::Instant::now();
    for _ in 0..2 {
        cb.record_failure_for_kind_at("edgar", SourceFailureKind::Timeout, "timed out", t0);
        assert!(!cb.is_open_at("edgar", SourceClass::Core, t0));
    }
    cb.record_failure_for_kind_at("edgar", SourceFailureKind::Timeout, "timed out", t0);
    assert!(cb.is_open_at("edgar", SourceClass::Core, t0));
    assert!(cb.is_open_at(
        "edgar",
        SourceClass::Core,
        t0 + CORE_CIRCUIT_COOLDOWN.saturating_sub(StdDuration::from_secs(1)),
    ));
    assert!(!cb.is_open_at("edgar", SourceClass::Core, t0 + CORE_CIRCUIT_COOLDOWN));
    cb.record_success("edgar");
    assert!(!cb.is_open_at("edgar", SourceClass::Core, t0));

    // 2. Service integration: 3x HTTP 403 on Core trips CircuitOpen, preserves last_good_sync_utc,
    // and short-circuits the 4th invocation without executing it.
    let db = Db::open_in_memory().await.unwrap();
    let cfg = AppConfig {
        core_timeout_ms: Some(30),
        ..Default::default()
    };
    let svc = CvcService::from_parts(cfg.clone(), db.clone(), SourceClients::new(&cfg).unwrap());
    svc.run_source_task("edgar_filing_diff", "AAPL", SourceClass::Core, async {
        Ok::<usize, CvcError>(1)
    })
    .await
    .unwrap();

    for sym in ["AAPL", "MSFT", "NVDA"] {
        let _ = svc
            .run_source_task("edgar_filing_diff", sym, SourceClass::Core, async {
                Err::<usize, CvcError>(CvcError::source(
                    "edgar_filing_text",
                    "HTTP 403: Access Denied",
                ))
            })
            .await;
    }

    let fourth = svc
        .run_source_task::<usize, _>("edgar_filing_diff", "GOOG", SourceClass::Core, async {
            panic!("core circuit should have prevented execution after 3x HTTP 403")
        })
        .await;
    assert!(fourth.is_err());

    let degraded = db
        .with_conn(|conn| crate::db::repo::list_degraded_sources_conn(conn, Some("GOOG")))
        .await
        .unwrap();
    assert_eq!(degraded.len(), 1);
    assert_eq!(degraded[0].source_name, "edgar_filing_diff");
    assert_eq!(degraded[0].failure_kind, SourceFailureKind::CircuitOpen);

    let aapl_degraded = db
        .with_conn(|conn| crate::db::repo::list_degraded_sources_conn(conn, Some("AAPL")))
        .await
        .unwrap();
    assert_eq!(aapl_degraded.len(), 1);
    assert!(aapl_degraded[0].last_good_sync_utc.is_some());

    // 3. 3x Timeout on Core also trips CircuitOpen.
    for sym in ["AAPL", "MSFT", "NVDA"] {
        let _ = svc
            .run_source_task("edgar", sym, SourceClass::Core, async {
                tokio::time::sleep(StdDuration::from_millis(80)).await;
                Ok::<usize, CvcError>(1)
            })
            .await;
    }
    let timeout_fourth = svc
        .run_source_task::<usize, _>("edgar", "GOOG", SourceClass::Core, async {
            panic!("core circuit should have prevented execution after 3x Timeout")
        })
        .await;
    assert!(timeout_fourth.is_err());
}

#[test]
fn normalize_unique_symbols_dedups_preserving_order() {
    let out = normalize_unique_symbols(vec![
        "nvda".into(),
        "AAPL".into(),
        "NVDA".into(),
        "aapl".into(),
        "msft".into(),
    ])
    .unwrap();
    assert_eq!(out, vec!["NVDA", "AAPL", "MSFT"]);
}

#[tokio::test]
async fn fred_release_dates_cache_roundtrips_and_merges_partial_updates() {
    use chrono::NaiveDate;
    use std::collections::BTreeMap;

    let db = Db::open_in_memory().await.unwrap();
    let cfg = AppConfig::default();
    let svc = CvcService::from_parts(cfg.clone(), db, SourceClients::new(&cfg).unwrap());

    let mut initial = BTreeMap::new();
    initial.insert(
        "CPI".to_string(),
        NaiveDate::from_ymd_opt(2026, 12, 15).unwrap(),
    );
    initial.insert(
        "NFP".to_string(),
        NaiveDate::from_ymd_opt(2027, 1, 8).unwrap(),
    );
    svc.save_cached_fred_release_dates(&initial).await;

    let loaded = svc.load_cached_fred_release_dates().await.unwrap();
    assert_eq!(loaded, initial);

    // Partial update overwrites CPI and adds PCE without wiping NFP.
    let mut merged = loaded;
    merged.insert(
        "CPI".to_string(),
        NaiveDate::from_ymd_opt(2027, 1, 13).unwrap(),
    );
    merged.insert(
        "PCE".to_string(),
        NaiveDate::from_ymd_opt(2027, 1, 29).unwrap(),
    );
    svc.save_cached_fred_release_dates(&merged).await;

    let reloaded = svc.load_cached_fred_release_dates().await.unwrap();
    assert_eq!(
        reloaded.get("NFP").copied(),
        NaiveDate::from_ymd_opt(2027, 1, 8)
    );
    assert_eq!(
        reloaded.get("CPI").copied(),
        NaiveDate::from_ymd_opt(2027, 1, 13)
    );
    assert_eq!(
        reloaded.get("PCE").copied(),
        NaiveDate::from_ymd_opt(2027, 1, 29)
    );
}
