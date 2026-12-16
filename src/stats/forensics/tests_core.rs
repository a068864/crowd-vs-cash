use crate::db::repo::SecXbrlQuarterRecord;

use super::super::issuers::{IssuerClass, MetricValue, PeriodBasis};
use super::accruals::{compute_dilution, compute_sbc_fcf};
use super::balance_sheet::compute_piotroski;
use super::compute_forensics;
use super::refinancing::compute_refinancing_cliff;
use super::types::{
    ForensicsInput, ForensicsStats, PiotroskiComponents, PiotroskiProfile, SbcFcfProfile,
};

fn rec(period_end: &str, fp: &str) -> SecXbrlQuarterRecord {
    SecXbrlQuarterRecord {
        symbol: "TEST".into(),
        period_end: period_end.into(),
        fiscal_period: fp.into(),
        form: "10-K".into(),
        updated_at: 0,
        ..Default::default()
    }
}

fn set(r: &mut SecXbrlQuarterRecord, f: impl FnOnce(&mut SecXbrlQuarterRecord)) {
    f(r);
}

pub(super) fn three_year_gc_rows() -> Vec<SecXbrlQuarterRecord> {
    let mut rows = Vec::new();
    // Three FYs: stable SBC, mild accruals
    for (i, (pe, ni, ocf, ta, rev)) in [
        ("2021-12-31", 100.0, 120.0, 1000.0, 500.0),
        ("2022-12-31", 150.0, 170.0, 1200.0, 600.0),
        ("2023-12-31", 200.0, 230.0, 1500.0, 700.0),
    ]
    .into_iter()
    .enumerate()
    {
        let mut r = rec(pe, "FY");
        set(&mut r, |r| {
            r.net_income_usd = Some(ni);
            r.ocf_usd = Some(ocf);
            r.total_assets_usd = Some(ta);
            r.revenue_usd = Some(rev);
            r.operating_income_usd = Some(ni * 1.2);
            r.equity_usd = Some(ta * 0.6);
            r.total_debt_usd = Some(ta * 0.2);
            r.cash_st_inv_usd = Some(100.0);
            r.diluted_shares = Some(100.0 + 5.0 * i as f64);
            r.sbc_usd = Some(30.0);
            r.capex_usd = Some(60.0);
            r.current_assets_usd = Some(ta * 0.4);
            r.current_liabilities_usd = Some(ta * 0.3);
            r.cogs_usd = Some(rev * 0.5);
            r.sga_usd = Some(rev * 0.2);
            r.ppe_net_usd = Some(ta * 0.4);
            r.accounts_receivable_usd = Some(rev * 0.15);
            r.inventory_usd = Some(rev * 0.1);
            r.total_liabilities_usd = Some(ta * 0.45);
            r.da_usd = Some(80.0);
        });
        rows.push(r);
    }
    // Ensure YoY improvements across the Piotroski signals (except no_dilution).
    let last = rows.last_mut().unwrap();
    last.total_assets_usd = Some(1300.0);
    last.total_debt_usd = Some(234.0);
    last.total_liabilities_usd = Some(546.0);
    last.current_liabilities_usd = Some(364.0);
    last.cogs_usd = Some(336.0);
    rows
}

#[test]
fn gc_issuer_computes_all_core_metrics() {
    let rows = three_year_gc_rows();
    let stats = compute_forensics(ForensicsInput {
        rows: &rows,
        issuer: IssuerClass::GeneralCorporate,
        cik: Some("0000320193"),
        ..Default::default()
    });
    assert!(stats.sbc_fcf.is_computed());
    assert!(stats.dilution.is_computed());
    assert!(stats.sloan_accruals.is_computed());
    assert!(stats.piotroski.is_computed());
    assert!(stats.beneish.is_computed());
    assert!(stats.working_capital_divergence.is_computed());
    assert!(stats.roic.is_computed());
    let sloan = stats.sloan_accruals.as_value().unwrap();
    // (200 - 230) / ((1300 + 1200)/2)
    assert!((sloan.ratio - (-30.0 / 1250.0)).abs() < 1e-4);
    let pio = stats.piotroski.as_value().unwrap();
    assert_eq!(pio.score, 8); // all 9 improving except no_dilution (shares grew 105->110)
    let ben = stats.beneish.as_value().unwrap();
    assert!(ben.m_score.is_some());
    assert!(ben.missing_components.is_empty());
}

#[test]
fn bank_issuer_gets_not_applicable_not_zero() {
    let rows = three_year_gc_rows();
    let stats = compute_forensics(ForensicsInput {
        rows: &rows,
        issuer: IssuerClass::BankOrInsurer,
        cik: None,
        ..Default::default()
    });
    assert!(matches!(stats.sbc_fcf, MetricValue::NotApplicable { .. }));
    assert!(matches!(
        stats.sloan_accruals,
        MetricValue::NotApplicable { .. }
    ));
    assert!(matches!(stats.piotroski, MetricValue::NotApplicable { .. }));
    assert!(matches!(stats.beneish, MetricValue::NotApplicable { .. }));
    assert!(matches!(stats.roic, MetricValue::NotApplicable { .. }));
    assert!(matches!(
        stats.refinancing_cliff,
        MetricValue::NotApplicable { .. }
    ));
    assert!(stats.dilution.is_computed()); // share counts valid for banks
}

#[test]
fn reit_issuer_gets_not_applicable_fcf() {
    let rows = three_year_gc_rows();
    let stats = compute_forensics(ForensicsInput {
        rows: &rows,
        issuer: IssuerClass::Reit,
        cik: None,
        ..Default::default()
    });
    assert!(matches!(stats.sbc_fcf, MetricValue::NotApplicable { .. }));
}

#[test]
fn missing_tags_yield_unavailable_listing_inputs() {
    let _rows = three_year_gc_rows();
    let mut minimal = rec("2023-12-31", "FY");
    minimal.net_income_usd = Some(10.0);
    let rows = vec![minimal];
    let stats = compute_forensics(ForensicsInput {
        rows: &rows,
        issuer: IssuerClass::GeneralCorporate,
        cik: None,
        ..Default::default()
    });
    match stats.sloan_accruals {
        MetricValue::Unavailable { missing_inputs } => {
            assert_eq!(missing_inputs, vec!["us-gaap:Assets".to_string()]);
        }
        other => panic!("expected Unavailable, got {other:?}"),
    }
}

#[test]
fn negative_fcf_is_computed_not_dropped() {
    let mut r = rec("2023-12-31", "FY");
    r.ocf_usd = Some(-50.0);
    r.capex_usd = Some(20.0);
    r.revenue_usd = Some(100.0);
    r.sbc_usd = Some(10.0);
    let stats = compute_sbc_fcf(&[&r], &[], IssuerClass::GeneralCorporate, None);
    let v = stats.as_value().unwrap();
    assert_eq!(v.fcf_ttm_usd, -70.0);
    assert_eq!(v.sbc_adjusted_fcf_ttm_usd, -80.0);
}

#[test]
fn split_jump_restricts_cagr_window() {
    let mut rows: Vec<SecXbrlQuarterRecord> = Vec::new();
    for (pe, sh) in [
        ("2020-12-31", 1000.0),
        ("2021-12-31", 2000.0), // 2:1 split
        ("2022-12-31", 2020.0),
        ("2023-12-31", 2030.0),
        ("2024-12-31", 2040.0),
        ("2025-12-31", 2050.0),
    ] {
        let mut r = rec(pe, "FY");
        r.diluted_shares = Some(sh);
        rows.push(r);
    }
    let stats = compute_dilution(&rows.iter().collect::<Vec<_>>(), &[], None);
    let v = stats.as_value().unwrap();
    assert!(v.split_adjusted);
    assert!(v.net_share_change_5y_pct.is_none());
    assert!(v.net_cost_per_share_retired_usd.is_none());
    let ratio: f64 = 2050.0 / 2020.0;
    let c3 = v.diluted_share_cagr_3y_pct.unwrap();
    assert!((c3 - (ratio.powf(1.0 / 3.0) - 1.0) * 100.0).abs() < 1e-2);
}

#[test]
fn split_jump_detects_small_integer_ratios() {
    use super::is_unadjusted_split_jump;
    // Canonical sub-2x forward splits, >0.5x reverse splits, and >=2x extremes must be detected.
    for (curr, prev) in [
        (150.0, 100.0),  // 3-for-2
        (125.0, 100.0),  // 5-for-4
        (133.33, 100.0), // 4-for-3 (rounded filing counts)
        (166.67, 100.0), // 5-for-3
        (175.0, 100.0),  // 7-for-4
        (100.0, 150.0),  // 2-for-3 reverse
        (75.0, 100.0),   // 3-for-4 reverse
        (200.0, 100.0),  // 2-for-1 (legacy extreme)
        (50.0, 100.0),   // 1-for-2 reverse (legacy extreme)
    ] {
        assert!(
            is_unadjusted_split_jump(curr, prev),
            "expected split jump for {curr}/{prev}"
        );
    }
    // Normal buybacks, organic dilution <= 20%, non-canonical jumps, and invalid inputs must return false.
    for (curr, prev) in [
        (100.0, 100.0), // unchanged
        (90.0, 100.0),  // 10% annual buyback
        (85.0, 100.0),  // 15% annual buyback
        (80.0, 100.0),  // 20% annual buyback
        (108.0, 100.0), // 8% organic dilution
        (110.0, 100.0), // 10% organic dilution
        (111.1, 100.0), // 11.1% organic dilution (formerly matched 10/9)
        (120.0, 100.0), // 20% organic dilution (formerly matched 6/5)
        (190.0, 100.0), // 1.9x non-canonical
        (0.0, 0.0),
        (0.0, 100.0),
        (-10.0, 100.0),
        (f64::INFINITY, 100.0),
        (100.0, f64::INFINITY),
        (f64::NAN, 100.0),
    ] {
        assert!(
            !is_unadjusted_split_jump(curr, prev),
            "expected no split jump for {curr}/{prev}"
        );
    }
}

#[test]
fn three_for_two_split_restricts_cagr_window() {
    let mut rows: Vec<SecXbrlQuarterRecord> = Vec::new();
    for (pe, sh) in [
        ("2020-12-31", 1000.0),
        ("2021-12-31", 1500.0), // 3-for-2 split
        ("2022-12-31", 1515.0),
        ("2023-12-31", 1530.0),
        ("2024-12-31", 1545.0),
        ("2025-12-31", 1560.0),
    ] {
        let mut r = rec(pe, "FY");
        r.diluted_shares = Some(sh);
        rows.push(r);
    }
    let stats = compute_dilution(&rows.iter().collect::<Vec<_>>(), &[], None);
    let v = stats.as_value().unwrap();
    assert!(v.split_adjusted);
    assert!(v.net_share_change_5y_pct.is_none());
    let ratio: f64 = 1560.0 / 1515.0;
    let c3 = v.diluted_share_cagr_3y_pct.unwrap();
    assert!((c3 - (ratio.powf(1.0 / 3.0) - 1.0) * 100.0).abs() < 1e-2);
}

#[test]
fn sbc_fcf_annual_fallback_rejects_zero_ocf_and_quarterly_keeps_edgar_url() {
    let mut zero_ocf = rec("2025-12-31", "FY");
    zero_ocf.ocf_usd = Some(0.0);
    zero_ocf.capex_usd = Some(10.0);
    zero_ocf.sbc_usd = Some(5.0);
    zero_ocf.revenue_usd = Some(100.0);
    let zero_res = compute_sbc_fcf(
        &[&zero_ocf],
        &[],
        IssuerClass::GeneralCorporate,
        Some("0000320193"),
    );
    let zero_val = zero_res
        .as_value()
        .expect("zero OCF must remain continuous rather than discontinuously unavailable");
    assert_eq!(zero_val.sbc_pct_ocf, None);
    assert!(
        zero_val
            .confidence_flags
            .contains(&"negative_ocf".to_string())
    );

    let prov_json = r#"{"ocf":{"accession_no":"0000320193-25-000001","form":"10-Q","filed":"2025-11-01","concept":"us-gaap:NetCashProvidedByUsedInOperatingActivities"}}"#;
    let q_rows: Vec<SecXbrlQuarterRecord> =
        ["2025-03-31", "2025-06-30", "2025-09-30", "2025-12-31"]
            .into_iter()
            .enumerate()
            .map(|(i, pe)| {
                let mut r = rec(pe, &format!("Q{}", i + 1));
                r.ocf_usd = Some(50.0);
                r.capex_usd = Some(10.0);
                r.sbc_usd = Some(15.0);
                r.revenue_usd = Some(100.0);
                r.fact_provenance_json = Some(prov_json.into());
                r
            })
            .collect();
    let fq: Vec<&SecXbrlQuarterRecord> = q_rows.iter().collect();
    match compute_sbc_fcf(&[], &fq, IssuerClass::GeneralCorporate, Some("0000320193")) {
        MetricValue::Computed {
            provenance: Some(p),
            ..
        } => {
            assert!(
                p.edgar_url.contains("320193"),
                "missing edgar_url: {:?}",
                p.edgar_url
            );
        }
        other => panic!("expected Computed with provenance, got {other:?}"),
    }
}

#[test]
fn sbc_pct_ocf_never_reports_negative_burn_on_cash_burning_ocf() {
    let mut r = rec("2023-12-31", "FY");
    set(&mut r, |r| {
        r.ocf_usd = Some(-50.0);
        r.capex_usd = Some(10.0);
        r.sbc_usd = Some(30.0);
        r.revenue_usd = Some(300.0);
    });
    let stats = compute_sbc_fcf(&[&r], &[], IssuerClass::GeneralCorporate, None);
    let v = stats.as_value().unwrap();
    assert_eq!(v.sbc_pct_ocf, None);
    assert!(v.confidence_flags.contains(&"negative_ocf".to_string()));
    assert!((v.sbc_pct_revenue - 10.0).abs() < 1e-9);
    assert_eq!(v.fcf_ttm_usd, -60.0);
    assert_eq!(v.sbc_adjusted_fcf_ttm_usd, -90.0);
}

#[test]
fn high_sbc_burn_fires_when_sbc_materially_drives_a_cash_burn() {
    use crate::stats::{EmpiricalFlagInputs, evaluate_empirical_flags};
    let forensics = ForensicsStats {
        issuer_class: IssuerClass::GeneralCorporate,
        sbc_fcf: MetricValue::Computed {
            value: SbcFcfProfile {
                ocf_ttm_usd: -50.0,
                capex_ttm_usd: 10.0,
                sbc_ttm_usd: 30.0,
                revenue_ttm_usd: 300.0,
                fcf_ttm_usd: -60.0,
                sbc_adjusted_fcf_ttm_usd: -90.0,
                sbc_pct_ocf: None,
                sbc_pct_revenue: 10.0,
                confidence_flags: vec!["negative_ocf".to_string()],
                period_basis: PeriodBasis::Ttm4Q,
                fcf_negative: true,
            },
            provenance: None,
        },
        dilution: MetricValue::Unavailable {
            missing_inputs: Vec::new(),
        },
        sloan_accruals: MetricValue::Unavailable {
            missing_inputs: Vec::new(),
        },
        piotroski: MetricValue::Unavailable {
            missing_inputs: Vec::new(),
        },
        beneish: MetricValue::Unavailable {
            missing_inputs: Vec::new(),
        },
        working_capital_divergence: MetricValue::Unavailable {
            missing_inputs: Vec::new(),
        },
        roic: MetricValue::Unavailable {
            missing_inputs: Vec::new(),
        },
        refinancing_cliff: MetricValue::Unavailable {
            missing_inputs: Vec::new(),
        },
        balance_sheet_delta: MetricValue::Unavailable {
            missing_inputs: Vec::new(),
        },
        acute_sec_shocks_90d: Vec::new(),
        acute_sec_events_90d: Vec::new(),
    };
    let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        forensics: Some(&forensics),
        ..EmpiricalFlagInputs::default()
    });
    assert!(
        flags.contains(&"high_sbc_burn".to_string()),
        "SBC at 60% of the burn magnitude must fire high_sbc_burn: {flags:?}"
    );
}

#[test]
fn sbc_fcf_period_basis_distinguishes_ttm_from_fy_fallback() {
    let mut r = rec("2025-12-31", "FY");
    set(&mut r, |r| {
        r.ocf_usd = Some(200.0);
        r.capex_usd = Some(50.0);
        r.sbc_usd = Some(30.0);
        r.revenue_usd = Some(400.0);
    });
    let fy_only = compute_sbc_fcf(&[&r], &[], IssuerClass::GeneralCorporate, None);
    match &fy_only {
        MetricValue::Computed { value, .. } => {
            assert_eq!(value.period_basis, PeriodBasis::LatestFy);
        }
        other => panic!("expected FY fallback profile, got {other:?}"),
    }

    let q_rows: Vec<SecXbrlQuarterRecord> =
        ["2025-03-31", "2025-06-30", "2025-09-30", "2025-12-31"]
            .into_iter()
            .enumerate()
            .map(|(i, pe)| {
                let mut q = rec(pe, &format!("Q{}", i + 1));
                set(&mut q, |q| {
                    q.ocf_usd = Some(50.0);
                    q.capex_usd = Some(10.0);
                    q.sbc_usd = Some(15.0);
                    q.revenue_usd = Some(100.0);
                });
                q
            })
            .collect();
    let fq: Vec<&SecXbrlQuarterRecord> = q_rows.iter().collect();
    let ttm = compute_sbc_fcf(&[], &fq, IssuerClass::GeneralCorporate, None);
    match &ttm {
        MetricValue::Computed { value, .. } => {
            assert_eq!(value.period_basis, PeriodBasis::Ttm4Q);
        }
        other => panic!("expected TTM profile, got {other:?}"),
    }
}

#[test]
fn piotroski_weak_requires_completeness_or_a_hopeless_best_case() {
    use crate::stats::{EmpiricalFlagInputs, evaluate_empirical_flags};
    let mk = |score: i64, available: i64, components: PiotroskiComponents| ForensicsStats {
        issuer_class: IssuerClass::GeneralCorporate,
        piotroski: MetricValue::Computed {
            value: PiotroskiProfile {
                components,
                score,
                available_components: available,
                latest_period_end: "2024-12-31".into(),
                prior_period_end: "2023-12-31".into(),
                is_weak: score <= 3 && (available == 9 || score + (9 - available) <= 3),
            },
            provenance: None,
        },
        dilution: MetricValue::Unavailable {
            missing_inputs: Vec::new(),
        },
        sbc_fcf: MetricValue::Unavailable {
            missing_inputs: Vec::new(),
        },
        sloan_accruals: MetricValue::Unavailable {
            missing_inputs: Vec::new(),
        },
        beneish: MetricValue::Unavailable {
            missing_inputs: Vec::new(),
        },
        working_capital_divergence: MetricValue::Unavailable {
            missing_inputs: Vec::new(),
        },
        roic: MetricValue::Unavailable {
            missing_inputs: Vec::new(),
        },
        refinancing_cliff: MetricValue::Unavailable {
            missing_inputs: Vec::new(),
        },
        balance_sheet_delta: MetricValue::Unavailable {
            missing_inputs: Vec::new(),
        },
        acute_sec_shocks_90d: Vec::new(),
        acute_sec_events_90d: Vec::new(),
    };
    let flags_of = |stats: &ForensicsStats| {
        evaluate_empirical_flags(&EmpiricalFlagInputs {
            forensics: Some(stats),
            ..EmpiricalFlagInputs::default()
        })
    };

    let excusable = mk(
        2,
        2,
        PiotroskiComponents {
            roa_positive: Some(true),
            cfo_positive: Some(true),
            ..Default::default()
        },
    );
    assert!(
        !flags_of(&excusable).contains(&"piotroski_weak".to_string()),
        "2 of 9 computable components cannot prove weakness"
    );

    let complete_weak = mk(
        1,
        9,
        PiotroskiComponents {
            roa_positive: Some(true),
            cfo_positive: Some(false),
            roa_improving: Some(false),
            accruals_quality: Some(false),
            leverage_decreasing: Some(false),
            liquidity_improving: Some(false),
            margin_improving: Some(false),
            turnover_improving: Some(false),
            no_dilution: Some(false),
        },
    );
    assert!(
        flags_of(&complete_weak).contains(&"piotroski_weak".to_string()),
        "1/9 complete must fire"
    );

    let hopeless = mk(
        1,
        7,
        PiotroskiComponents {
            roa_positive: Some(true),
            cfo_positive: Some(false),
            roa_improving: Some(false),
            accruals_quality: Some(false),
            leverage_decreasing: Some(false),
            liquidity_improving: Some(false),
            margin_improving: Some(false),
            turnover_improving: None,
            no_dilution: None,
        },
    );
    assert!(
        flags_of(&hopeless).contains(&"piotroski_weak".to_string()),
        "best case 3/9 is still weak and must fire"
    );
}

#[test]
fn balance_sheet_delta_computes_debt_and_lease_deltas_and_suppresses_banks() {
    use crate::stats::MetricNullReason;

    let mut fy25 = rec("2025-12-27", "FY");
    fy25.form = "10-K".into();
    fy25.total_debt_usd = Some(4_096_000_000.0);
    fy25.operating_lease_liability_usd = Some(784_000_000.0);

    let mut q3_26 = rec("2026-09-26", "Q3");
    q3_26.form = "10-Q".into();
    q3_26.total_debt_usd = Some(7_079_000_000.0);
    q3_26.operating_lease_liability_usd = Some(2_132_000_000.0);

    let stats = compute_forensics(ForensicsInput {
        rows: &[fy25.clone(), q3_26.clone()],
        issuer: IssuerClass::GeneralCorporate,
        cik: None,
        ..Default::default()
    });
    let bs = stats
        .balance_sheet_delta
        .as_value()
        .expect("bs delta computed");
    assert_eq!(bs.comparison_label, "Q3'26 vs FY25");
    assert_eq!(bs.gross_debt_delta_usd, Some(2_983_000_000.0));
    assert_eq!(bs.operating_lease_delta_usd, Some(1_348_000_000.0));

    // Interim-only filing yields typed NotApplicableInterim for Beneish M.
    assert_eq!(
        stats.beneish.null_reason(IssuerClass::GeneralCorporate),
        Some(MetricNullReason::NotApplicableInterim)
    );

    // Banks suppress balance sheet debt/lease deltas as NotApplicableIssuerClass.
    let bank_stats = compute_forensics(ForensicsInput {
        rows: &[fy25, q3_26],
        issuer: IssuerClass::BankOrInsurer,
        cik: None,
        ..Default::default()
    });
    assert!(matches!(
        bank_stats.balance_sheet_delta,
        MetricValue::NotApplicable { .. }
    ));
    assert_eq!(
        bank_stats
            .balance_sheet_delta
            .null_reason(IssuerClass::BankOrInsurer),
        Some(MetricNullReason::NotApplicableIssuerClass {
            issuer_class: IssuerClass::BankOrInsurer
        })
    );
}

#[test]
fn fcf_provenance_matches_fy_fallback_when_quarterly_cashflow_is_incomplete() {
    use super::helpers::{fcf_provenance, ttm_fcf_usd};

    let mut q1 = rec("2025-03-31", "Q1");
    q1.ocf_usd = Some(100.0);
    q1.capex_usd = Some(20.0);
    let mut q2 = rec("2025-06-30", "Q2");
    q2.ocf_usd = Some(100.0);
    q2.capex_usd = Some(20.0);
    let mut q3 = rec("2025-09-30", "Q3");
    q3.ocf_usd = Some(100.0);
    q3.capex_usd = Some(20.0);
    let mut q4 = rec("2025-12-31", "Q4");
    q4.accession_no = Some("0000320193-26-000099".into());
    q4.ocf_usd = None;
    q4.capex_usd = None;

    let mut fy25 = rec("2025-12-31", "FY");
    fy25.form = "10-K".into();
    fy25.accession_no = Some("0000320193-26-000010".into());
    fy25.ocf_usd = Some(400.0);
    fy25.capex_usd = Some(80.0);
    fy25.fact_provenance_json = Some(
        serde_json::json!({
            "ocf": {
                "accession_no": "0000320193-26-000010",
                "form": "10-K",
                "filed": "2026-02-01",
                "concept": "us-gaap:NetCashProvidedByUsedInOperatingActivities"
            },
            "capex": {
                "accession_no": "0000320193-26-000010",
                "form": "10-K",
                "filed": "2026-02-01",
                "concept": "us-gaap:PaymentsToAcquirePropertyPlantAndEquipment"
            }
        })
        .to_string(),
    );

    let rows = [q1, q2, q3, q4, fy25];
    assert_eq!(ttm_fcf_usd(&rows), Some(320.0));
    let prov = fcf_provenance(&rows, Some("0000320193")).expect("fy fallback provenance");
    assert_eq!(prov.accession_no, "0000320193-26-000010");
}

#[test]
fn exact_2x_and_halfx_splits_yield_none_in_piotroski_and_unavailable_in_short_tail_dilution() {
    let mut fy24 = rec("2024-12-31", "FY");
    fy24.net_income_usd = Some(100.0);
    fy24.ocf_usd = Some(120.0);
    fy24.total_assets_usd = Some(1000.0);
    fy24.current_assets_usd = Some(400.0);
    fy24.current_liabilities_usd = Some(200.0);
    fy24.revenue_usd = Some(800.0);
    fy24.cogs_usd = Some(400.0);
    fy24.total_debt_usd = Some(100.0);
    fy24.diluted_shares = Some(100.0);

    let mut fy25 = fy24.clone();
    fy25.period_end = "2025-12-31".into();
    fy25.diluted_shares = Some(200.0); // exact 2:1 split

    let pio_2x = compute_piotroski(&[&fy24, &fy25], IssuerClass::GeneralCorporate, &[], None)
        .as_value()
        .cloned()
        .unwrap();
    assert_eq!(pio_2x.components.no_dilution, None);

    fy25.diluted_shares = Some(50.0); // exact 1:2 reverse split
    let pio_half = compute_piotroski(&[&fy24, &fy25], IssuerClass::GeneralCorporate, &[], None)
        .as_value()
        .cloned()
        .unwrap();
    assert_eq!(pio_half.components.no_dilution, None);

    // Recent split leaving only 3 consistent tail points (< 4 required for 3y CAGR)
    let mut fy22 = rec("2022-12-31", "FY");
    fy22.diluted_shares = Some(100.0);
    let mut fy23 = rec("2023-12-31", "FY");
    fy23.diluted_shares = Some(200.0); // 2:1 split boundary -> tail starts at fy23 (len 3)
    let mut fy24_d = rec("2024-12-31", "FY");
    fy24_d.diluted_shares = Some(202.0);
    let mut fy25_d = rec("2025-12-31", "FY");
    fy25_d.diluted_shares = Some(204.0);
    let dil = compute_dilution(&[&fy22, &fy23, &fy24_d, &fy25_d], &[], None);
    assert_eq!(
        dil,
        MetricValue::Unavailable {
            missing_inputs: vec!["split_consistent_shares".to_string()],
        }
    );
}

#[test]
fn refinancing_cliff_handles_missing_and_explicit_zero_debt_across_4q_and_fy() {
    // 1. FY path with total_debt_usd = None -> Unavailable (never debt-free).
    let mut fy_missing_debt = rec("2025-12-31", "FY");
    fy_missing_debt.operating_income_usd = Some(100.0);
    fy_missing_debt.interest_expense_usd = Some(5.0);
    fy_missing_debt.total_debt_usd = None;
    let fy_res = compute_refinancing_cliff(ForensicsInput {
        rows: &[fy_missing_debt.clone()],
        issuer: IssuerClass::GeneralCorporate,
        ..Default::default()
    });
    assert_eq!(
        fy_res,
        MetricValue::Unavailable {
            missing_inputs: vec!["us-gaap:LongTermDebtNoncurrent".to_string()],
        }
    );

    // 2. FY path with explicit total_debt_usd = Some(0.0) -> NotApplicable("debt-free").
    let mut fy_zero_debt = fy_missing_debt;
    fy_zero_debt.interest_expense_usd = None;
    fy_zero_debt.total_debt_usd = Some(0.0);
    assert!(matches!(
        compute_refinancing_cliff(ForensicsInput {
            rows: &[fy_zero_debt],
            issuer: IssuerClass::GeneralCorporate,
            ..Default::default()
        }),
        MetricValue::NotApplicable { .. }
    ));

    // 3. 4Q path with total_debt_usd = None -> Unavailable.
    let q_missing_debt: Vec<SecXbrlQuarterRecord> = [
        ("2025-03-31", "Q1"),
        ("2025-06-30", "Q2"),
        ("2025-09-30", "Q3"),
        ("2025-12-31", "Q4"),
    ]
    .into_iter()
    .map(|(pe, fp)| {
        let mut q = rec(pe, fp);
        q.form = "10-Q".into();
        q.operating_income_usd = Some(25.0);
        q.interest_expense_usd = Some(1.0);
        q.total_debt_usd = None;
        q
    })
    .collect();
    assert!(matches!(
        compute_refinancing_cliff(ForensicsInput {
            rows: &q_missing_debt,
            issuer: IssuerClass::GeneralCorporate,
            ..Default::default()
        }),
        MetricValue::Unavailable { .. }
    ));

    // 4. 4Q path with explicit total_debt_usd = Some(0.0) and omitted interest_expense -> NotApplicable("debt-free").
    let mut q_zero_debt = q_missing_debt;
    for q in &mut q_zero_debt {
        q.interest_expense_usd = None;
        q.total_debt_usd = Some(0.0);
    }
    assert!(matches!(
        compute_refinancing_cliff(ForensicsInput {
            rows: &q_zero_debt,
            issuer: IssuerClass::GeneralCorporate,
            ..Default::default()
        }),
        MetricValue::NotApplicable { .. }
    ));
}

#[test]
fn acute_event_future_skew_window_matches_empirical_flags() {
    use crate::db::repo::{SecAcuteEventKind, SecAcuteEventRecord};
    use crate::stats::{EmpiricalFlagInputs, evaluate_empirical_flags};

    let as_of = "2026-01-10";
    let ev = |date: &str| SecAcuteEventRecord {
        symbol: "TEST".into(),
        accession_no: "0000000000-26-000001".into(),
        event_kind: SecAcuteEventKind::Item402NonRelianceRestatement,
        form: "8-K".into(),
        item_code: Some("4.02".into()),
        filing_date: date.into(),
        acceptance_datetime: None,
        updated_at: 0,
        ..Default::default()
    };
    let forensics_counts = |events: &[SecAcuteEventRecord]| {
        let f = compute_forensics(ForensicsInput {
            acute_events: events,
            as_of_date: Some(as_of),
            ..Default::default()
        });
        (f.acute_sec_shocks_90d.len(), f.acute_sec_events_90d.len())
    };
    let flag_counts = |events: &[SecAcuteEventRecord]| {
        evaluate_empirical_flags(&EmpiricalFlagInputs {
            acute_events: Some(events),
            as_of: Some(as_of),
            ..EmpiricalFlagInputs::default()
        })
        .iter()
        .filter(|f| f.starts_with("sec_"))
        .count()
    };

    // +3d is beyond the shared skew tolerance: neither consumer may count it.
    let future = [ev("2026-01-13")];
    assert_eq!(forensics_counts(&future), (0, 0));
    assert_eq!(flag_counts(&future), 0);

    // +1d is inside tolerance: both consumers must count it identically.
    let skew = [ev("2026-01-11")];
    assert_eq!(forensics_counts(&skew), (1, 1));
    assert!(flag_counts(&skew) > 0);
}

#[test]
fn test_52_53_week_and_non_calendar_fiscal_quarter_labels() {
    use super::helpers::fiscal_period_label;

    // NVDA: FY26 ended 2026-01-25 (late Jan FYE); period_end 2026-10-25 is Q3'27.
    let mut nvda_fy26 = rec("2026-01-25", "FY");
    nvda_fy26.filed_date = Some("2026-02-25".into());
    let mut nvda_q3 = rec("2026-10-25", "Q3");
    nvda_q3.form = "10-Q".into();
    nvda_q3.filed_date = Some("2026-12-09".into());
    assert_eq!(
        fiscal_period_label("2026-10-25", "Q3", &[nvda_fy26.clone(), nvda_q3.clone()]),
        "Q3'27",
        "Jan-FYE Q3 ending 2026-10-25 after FY26 (2026-01-25) must label Q3'27"
    );
    assert_eq!(
        fiscal_period_label("2026-01-25", "FY", &[nvda_fy26, nvda_q3]),
        "FY26",
        "FY26 anchor must remain FY26"
    );

    // TSLA: Dec FYE (FY25 ended 2025-12-31); Q3 2026-09-30 is Q3'26.
    let tsla_fy25 = rec("2025-12-31", "FY");
    let mut tsla_q3 = rec("2026-09-30", "Q3");
    tsla_q3.form = "10-Q".into();
    assert_eq!(
        fiscal_period_label("2026-09-30", "Q3", &[tsla_fy25, tsla_q3]),
        "Q3'26",
        "Dec-FYE Q3 ending 2026-09-30 after FY25 (2025-12-31) must label Q3'26"
    );

    // 52/53-week Sep/Oct FYE: FY26 ended 2026-09-26, Q1 ended 2026-12-26 -> Q1'27.
    let aapl_fy26 = rec("2026-09-26", "FY");
    let mut aapl_q1 = rec("2026-12-26", "Q1");
    aapl_q1.form = "10-Q".into();
    assert_eq!(
        fiscal_period_label("2026-12-26", "Q1", &[aapl_fy26, aapl_q1]),
        "Q1'27",
        "52/53-week late-Sep FYE Q1 ending 2026-12-26 after FY26 must label Q1'27"
    );
}

#[test]
fn refinancing_cliff_offline_fallback_oas_uses_historical_medians() {
    use super::refinancing::RefinancingRateBasis;

    let mut ig_fy = rec("2025-12-31", "FY");
    ig_fy.operating_income_usd = Some(100_000_000.0); // 10x coverage -> IG branch
    ig_fy.interest_expense_usd = Some(10_000_000.0);
    ig_fy.total_debt_usd = Some(250_000_000.0);
    ig_fy.short_term_debt_usd = Some(50_000_000.0);
    ig_fy.cash_st_inv_usd = Some(20_000_000.0);

    let ig_res = compute_refinancing_cliff(ForensicsInput {
        rows: &[ig_fy.clone()],
        issuer: IssuerClass::GeneralCorporate,
        benchmark_5y_treasury_pct: None,
        ig_oas_pct: None,
        hy_oas_pct: None,
        ..Default::default()
    });
    let ig = ig_res.as_value().expect("IG fallback should compute");
    assert_eq!(
        ig.benchmark_rate_basis,
        RefinancingRateBasis::ConservativeFallbackConstants
    );
    assert_eq!(ig.benchmark_credit_spread_pct, 1.15);
    assert_eq!(ig.benchmark_refi_rate_pct, 5.40);

    let mut hy_fy = ig_fy;
    hy_fy.operating_income_usd = Some(30_000_000.0); // 3.0x coverage (< 4.0x) -> HY branch
    let hy_res = compute_refinancing_cliff(ForensicsInput {
        rows: &[hy_fy],
        issuer: IssuerClass::GeneralCorporate,
        benchmark_5y_treasury_pct: None,
        ig_oas_pct: None,
        hy_oas_pct: None,
        ..Default::default()
    });
    let hy = hy_res.as_value().expect("HY fallback should compute");
    assert_eq!(hy.benchmark_credit_spread_pct, 3.75);
    assert_eq!(hy.benchmark_refi_rate_pct, 8.00);
}
