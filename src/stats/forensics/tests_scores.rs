use crate::db::repo::SecXbrlQuarterRecord;

use super::super::issuers::{IssuerClass, MetricNullReason, MetricValue};
use super::super::round4;
use super::accruals::{compute_beneish, compute_sloan};
use super::balance_sheet::compute_piotroski;
use super::compute_forensics;
use super::types::ForensicsInput;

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

#[test]
fn beneish_missing_components_reported() {
    let mut rows: Vec<SecXbrlQuarterRecord> = Vec::new();
    for pe in ["2022-12-31", "2023-12-31"] {
        let mut r = rec(pe, "FY");
        r.revenue_usd = Some(600.0);
        r.net_income_usd = Some(50.0);
        r.ocf_usd = Some(40.0);
        r.total_assets_usd = Some(1200.0);
        r.accounts_receivable_usd = Some(90.0);
        r.current_assets_usd = Some(400.0);
        r.ppe_net_usd = Some(500.0);
        rows.push(r);
    }
    let stats = compute_beneish(
        &rows.iter().collect::<Vec<_>>(),
        IssuerClass::GeneralCorporate,
        None,
    );
    match stats {
        MetricValue::Computed { value, .. } => {
            assert!(value.m_score.is_none());
            assert_eq!(value.missing_components.len(), 4);
            assert!(value.missing_components.contains(&"SGAI".to_string()));
        }
        other => panic!("expected Computed partial, got {other:?}"),
    }
}

#[test]
fn piotroski_leverage_compares_one_basis_across_years() {
    let mut t = rec("2024-12-31", "FY");
    set(&mut t, |r| {
        r.total_assets_usd = Some(1000.0);
        r.total_liabilities_usd = Some(900.0);
        r.total_debt_usd = Some(250.0);
    });
    let mut p = rec("2023-12-31", "FY");
    set(&mut p, |r| {
        r.total_assets_usd = Some(1000.0);
        r.total_debt_usd = Some(300.0);
    });
    for r in [&mut t, &mut p] {
        set(r, |r| {
            r.net_income_usd = Some(100.0);
            r.ocf_usd = Some(120.0);
            r.revenue_usd = Some(500.0);
            r.cogs_usd = Some(300.0);
            r.current_assets_usd = Some(400.0);
            r.current_liabilities_usd = Some(200.0);
            r.diluted_shares = Some(1000.0);
        });
    }
    let rows = [p, t];
    let stats = compute_piotroski(
        &rows.iter().collect::<Vec<_>>(),
        IssuerClass::GeneralCorporate,
        &[],
        None,
    );
    let v = stats.as_value().unwrap();
    assert_eq!(
        v.components.leverage_decreasing,
        Some(true),
        "leverage must be judged on one basis (debt/TA): {v:?}"
    );
}

#[test]
fn piotroski_roa_and_turnover_are_none_on_negative_total_assets() {
    let mut t = rec("2024-12-31", "FY");
    set(&mut t, |r| {
        r.total_assets_usd = Some(-500.0);
        r.net_income_usd = Some(100.0);
    });
    let mut p = rec("2023-12-31", "FY");
    set(&mut p, |r| {
        r.total_assets_usd = Some(1000.0);
        r.net_income_usd = Some(50.0);
    });
    for r in [&mut t, &mut p] {
        set(r, |r| {
            r.ocf_usd = Some(120.0);
            r.revenue_usd = Some(500.0);
            r.cogs_usd = Some(300.0);
            r.total_liabilities_usd = Some(600.0);
            r.current_assets_usd = Some(400.0);
            r.current_liabilities_usd = Some(200.0);
            r.diluted_shares = Some(1000.0);
        });
    }
    let rows = [p, t];
    let stats = compute_piotroski(
        &rows.iter().collect::<Vec<_>>(),
        IssuerClass::GeneralCorporate,
        &[],
        None,
    );
    assert!(
        matches!(
            &stats,
            MetricValue::Unavailable { missing_inputs }
                if missing_inputs.contains(&"us-gaap:Assets".to_string())
        ),
        "negative total_assets invalidates ROA/leverage/turnover (<6 signals), got {stats:?}"
    );
}

#[test]
fn beneish_refuses_m_score_on_negative_total_assets() {
    let mut rows: Vec<SecXbrlQuarterRecord> = Vec::new();
    for (pe, ta) in [("2023-12-31", 1000.0), ("2024-12-31", -500.0)] {
        let mut r = rec(pe, "FY");
        set(&mut r, |r| {
            r.revenue_usd = Some(600.0);
            r.cogs_usd = Some(400.0);
            r.sga_usd = Some(100.0);
            r.net_income_usd = Some(50.0);
            r.ocf_usd = Some(40.0);
            r.accounts_receivable_usd = Some(90.0);
            r.current_assets_usd = Some(400.0);
            r.ppe_net_usd = Some(500.0);
            r.da_usd = Some(50.0);
            r.total_assets_usd = Some(ta);
            r.total_liabilities_usd = Some(900.0);
        });
        rows.push(r);
    }
    let stats = compute_beneish(
        &rows.iter().collect::<Vec<_>>(),
        IssuerClass::GeneralCorporate,
        None,
    );
    match stats {
        MetricValue::Computed { value, .. } => {
            assert!(
                value.m_score.is_none(),
                "negative TA must not produce an M-Score: {:?}",
                value.m_score
            );
            assert!(value.missing_components.contains(&"TATA".to_string()));
            assert!(value.missing_components.contains(&"LVGI".to_string()));
        }
        other => panic!("expected Computed with missing components, got {other:?}"),
    }
}

#[test]
fn sloan_rejects_negative_average_total_assets() {
    let mut t = rec("2024-12-31", "FY");
    set(&mut t, |r| {
        r.net_income_usd = Some(50.0);
        r.ocf_usd = Some(0.0);
        r.total_assets_usd = Some(100.0);
    });
    let mut p = rec("2023-12-31", "FY");
    set(&mut p, |r| {
        r.net_income_usd = Some(50.0);
        r.ocf_usd = Some(0.0);
        r.total_assets_usd = Some(-300.0);
    });
    let rows = [p, t];
    let stats = compute_sloan(
        &rows.iter().collect::<Vec<_>>(),
        IssuerClass::GeneralCorporate,
        None,
    );
    assert!(matches!(
        stats.null_reason(IssuerClass::GeneralCorporate),
        Some(MetricNullReason::NotApplicableNegativeBase { .. })
    ));
}

#[test]
fn piotroski_unavailable_reports_the_actually_missing_inputs() {
    let mut t = rec("2024-12-31", "FY");
    let mut p = rec("2023-12-31", "FY");
    for r in [&mut t, &mut p] {
        set(r, |r| {
            r.net_income_usd = Some(100.0);
            r.ocf_usd = Some(120.0);
            r.total_assets_usd = Some(1000.0);
            r.cogs_usd = Some(300.0);
            r.diluted_shares = Some(1000.0);
            r.current_assets_usd = Some(400.0);
        });
    }
    let rows = [p, t];
    let stats = compute_piotroski(
        &rows.iter().collect::<Vec<_>>(),
        IssuerClass::GeneralCorporate,
        &[],
        None,
    );
    match stats {
        MetricValue::Unavailable { missing_inputs } => {
            assert!(
                missing_inputs.contains(&"us-gaap:Revenues".to_string()),
                "{missing_inputs:?}"
            );
            assert!(
                missing_inputs.contains(&"us-gaap:Liabilities".to_string()),
                "{missing_inputs:?}"
            );
            assert!(
                missing_inputs.contains(&"us-gaap:LiabilitiesCurrent".to_string()),
                "{missing_inputs:?}"
            );
            assert!(
                !missing_inputs.contains(&"us-gaap:NetIncomeLoss".to_string()),
                "net_income is present: {missing_inputs:?}"
            );
            assert!(
                !missing_inputs.contains(&"us-gaap:Assets".to_string()),
                "total_assets is present: {missing_inputs:?}"
            );
            assert!(
                !missing_inputs.contains(
                    &"us-gaap:WeightedAverageNumberOfDilutedSharesOutstanding".to_string()
                ),
                "diluted_shares is present: {missing_inputs:?}"
            );
        }
        other => panic!("expected Unavailable (5 of 9 components), got {other:?}"),
    }
}

#[test]
fn piotroski_profile_reports_available_components() {
    let mut t = rec("2024-12-31", "FY");
    let mut p = rec("2023-12-31", "FY");
    for r in [&mut t, &mut p] {
        set(r, |r| {
            r.net_income_usd = Some(100.0);
            r.ocf_usd = Some(120.0);
            r.total_assets_usd = Some(1000.0);
            r.revenue_usd = Some(500.0);
            r.total_liabilities_usd = Some(600.0);
            r.current_assets_usd = Some(400.0);
            r.current_liabilities_usd = Some(200.0);
        });
    }
    set(&mut t, |r| {
        r.net_income_usd = Some(150.0);
        r.ocf_usd = Some(200.0);
        r.revenue_usd = Some(600.0);
        r.current_assets_usd = Some(500.0);
    });
    let rows = [p, t];
    let stats = compute_piotroski(
        &rows.iter().collect::<Vec<_>>(),
        IssuerClass::GeneralCorporate,
        &[],
        None,
    );
    let v = stats.as_value().unwrap();
    assert_eq!(v.available_components, 7);
    assert_eq!(v.score, 6);
}

#[test]
fn piotroski_uses_average_total_assets_for_roa() {
    let mut p2 = rec("2022-12-31", "FY");
    set(&mut p2, |r| {
        r.total_assets_usd = Some(1000.0);
    });
    let mut p = rec("2023-12-31", "FY");
    set(&mut p, |r| {
        r.net_income_usd = Some(100.0);
        r.total_assets_usd = Some(1000.0); // avg = 1000 -> ROA_p = 10.0%
    });
    let mut t = rec("2024-12-31", "FY");
    set(&mut t, |r| {
        r.net_income_usd = Some(220.0);
        r.total_assets_usd = Some(3000.0); // ending ROA_t = 7.33% (< 10%), avg TA = 2000 -> avg ROA_t = 11.0% (> 10%)
    });
    for r in [&mut p, &mut t] {
        set(r, |r| {
            r.ocf_usd = Some(250.0);
            r.revenue_usd = Some(1000.0);
            r.cogs_usd = Some(500.0);
            r.total_liabilities_usd = Some(400.0);
            r.current_assets_usd = Some(400.0);
            r.current_liabilities_usd = Some(200.0);
            r.diluted_shares = Some(1000.0);
        });
    }
    let rows = [p2, p, t];
    let stats = compute_piotroski(
        &rows.iter().collect::<Vec<_>>(),
        IssuerClass::GeneralCorporate,
        &[],
        None,
    );
    let v = stats.as_value().expect("piotroski computed");
    assert_eq!(
        v.components.roa_improving,
        Some(true),
        "avg-asset ROA (220/2000 = 11% > 100/1000 = 10%) must report roa_improving = true"
    );
}

#[test]
fn piotroski_uses_consistent_ending_assets_when_t_minus_2_is_absent() {
    let mut p = rec("2023-12-31", "FY");
    set(&mut p, |r| {
        r.net_income_usd = Some(100.0);
        r.total_assets_usd = Some(1000.0); // ending ROA_p = 10.0%
    });
    let mut t = rec("2024-12-31", "FY");
    set(&mut t, |r| {
        r.net_income_usd = Some(106.0);
        r.total_assets_usd = Some(1100.0); // ending ROA_t = 9.64% < 10.0% (avg would be 10.1% -> false positive!)
    });
    for r in [&mut p, &mut t] {
        set(r, |r| {
            r.ocf_usd = Some(250.0);
            r.revenue_usd = Some(1000.0);
            r.cogs_usd = Some(500.0);
            r.total_liabilities_usd = Some(400.0);
            r.current_assets_usd = Some(400.0);
            r.current_liabilities_usd = Some(200.0);
            r.diluted_shares = Some(1000.0);
        });
    }
    let rows = [p, t];
    let stats = compute_piotroski(
        &rows.iter().collect::<Vec<_>>(),
        IssuerClass::GeneralCorporate,
        &[],
        None,
    );
    let v = stats.as_value().expect("piotroski computed");
    assert_eq!(
        v.components.roa_improving,
        Some(false),
        "when t-2 is absent, ROA must compare ending-asset ROA on both years (9.64% < 10.0%)"
    );
}

#[test]
fn beneish_marks_restated_inputs_from_amendment_filings() {
    let mut rows: Vec<SecXbrlQuarterRecord> = Vec::new();
    for (pe, form) in [("2023-12-31", "10-K"), ("2024-12-31", "10-K/A")] {
        let mut r = rec(pe, "FY");
        r.form = form.into();
        set(&mut r, |r| {
            r.revenue_usd = Some(600.0);
            r.cogs_usd = Some(400.0);
            r.sga_usd = Some(100.0);
            r.net_income_usd = Some(50.0);
            r.ocf_usd = Some(40.0);
            r.accounts_receivable_usd = Some(90.0);
            r.current_assets_usd = Some(400.0);
            r.ppe_net_usd = Some(500.0);
            r.da_usd = Some(50.0);
            r.total_assets_usd = Some(1000.0);
            r.total_liabilities_usd = Some(900.0);
        });
        rows.push(r);
    }
    let stats = compute_beneish(
        &rows.iter().collect::<Vec<_>>(),
        IssuerClass::GeneralCorporate,
        None,
    );
    match stats {
        MetricValue::Computed { value, .. } => {
            assert!(
                value.restated_inputs,
                "a 10-K/A input period must set restated_inputs"
            );
        }
        other => panic!("expected Computed profile, got {other:?}"),
    }

    let mut clean = rows;
    clean[1].form = "10-K".into();
    let stats = compute_beneish(
        &clean.iter().collect::<Vec<_>>(),
        IssuerClass::GeneralCorporate,
        None,
    );
    match stats {
        MetricValue::Computed { value, .. } => {
            assert!(!value.restated_inputs);
        }
        other => panic!("expected Computed profile, got {other:?}"),
    }
}

#[test]
fn provenance_uses_fact_provenance_json() {
    let mut r = rec("2023-12-31", "FY");
    r.net_income_usd = Some(100.0);
    r.ocf_usd = Some(120.0);
    r.total_assets_usd = Some(1000.0);
    r.fact_provenance_json = Some(
        r#"{"net_income":{"accession_no":"0001","form":"10-K","filed":"2024-02-10","concept":"us-gaap:NetIncomeLoss"},"ocf":{"accession_no":"0001","form":"10-K","filed":"2024-02-10","concept":"us-gaap:NetCashProvidedByUsedInOperatingActivities"},"total_assets":{"accession_no":"0001","form":"10-K","filed":"2024-02-10","concept":"us-gaap:Assets"}}"#.into(),
    );
    let mut p = r.clone();
    p.period_end = "2022-12-31".into();
    let rows = [p, r];
    let stats = compute_sloan(
        &rows.iter().collect::<Vec<_>>(),
        IssuerClass::GeneralCorporate,
        Some("0000320193"),
    );
    match stats {
        MetricValue::Computed {
            provenance: Some(p),
            ..
        } => {
            assert_eq!(p.accession_no, "0001");
            assert_eq!(p.xbrl_tags.len(), 3);
            assert!(p.edgar_url.contains("320193"));
        }
        other => panic!("expected provenance, got {other:?}"),
    }
}

#[test]
fn sloan_cash_flow_accruals_ignores_ma_balance_sheet_jump_and_handles_nonpos_assets() {
    // Prior-year Q4/FY anchor plus 4 quarters where M&A swells AR/Inventory/Current Assets
    // while TTM_NI == TTM_OCF -> cash-flow Sloan accruals must be 0.0.
    let mut prev_q4 = rec("2024-12-31", "Q4");
    set(&mut prev_q4, |r| {
        r.form = "10-Q".into();
        r.total_assets_usd = Some(1000.0);
        r.accounts_receivable_usd = Some(100.0);
        r.inventory_usd = Some(80.0);
        r.current_assets_usd = Some(300.0);
        r.current_liabilities_usd = Some(200.0);
    });
    let quarters: Vec<SecXbrlQuarterRecord> = [
        ("2025-03-31", "Q1", 1000.0, 100.0, 80.0, 300.0, 200.0),
        ("2025-06-30", "Q2", 1000.0, 100.0, 80.0, 300.0, 200.0),
        ("2025-09-30", "Q3", 1000.0, 100.0, 80.0, 300.0, 200.0),
        ("2025-12-31", "Q4", 2000.0, 600.0, 500.0, 1400.0, 400.0),
    ]
    .into_iter()
    .map(|(pe, fp, ta, ar, inv, ca, cl)| {
        let mut q = rec(pe, fp);
        q.form = "10-Q".into();
        q.net_income_usd = Some(25.0);
        q.ocf_usd = Some(25.0);
        q.total_assets_usd = Some(ta);
        q.accounts_receivable_usd = Some(ar);
        q.inventory_usd = Some(inv);
        q.current_assets_usd = Some(ca);
        q.current_liabilities_usd = Some(cl);
        q
    })
    .collect();
    let mut rows = vec![prev_q4];
    rows.extend(quarters);
    let stats = compute_forensics(ForensicsInput {
        rows: &rows,
        issuer: IssuerClass::GeneralCorporate,
        cik: None,
        ..Default::default()
    });
    let sloan = stats
        .sloan_accruals
        .as_value()
        .expect("cash-flow Sloan accruals must compute from TTM NI/OCF and avg assets");
    assert!((sloan.ratio - 0.0).abs() < 1e-9);
    assert!((sloan.avg_total_assets_usd - 1500.0).abs() < 1e-6);

    // Missing OCF returns MissingXbrl
    let mut missing_ocf = rows.clone();
    missing_ocf.last_mut().unwrap().ocf_usd = None;
    let missing_stats = compute_forensics(ForensicsInput {
        rows: &missing_ocf,
        issuer: IssuerClass::GeneralCorporate,
        cik: None,
        ..Default::default()
    });
    assert!(matches!(
        missing_stats
            .sloan_accruals
            .null_reason(IssuerClass::GeneralCorporate),
        Some(MetricNullReason::MissingXbrl { .. })
    ));

    // avg_assets <= 0 on TTM 4Q path returns NotApplicableNegativeBase
    let mut nonpos_ttm = rows;
    nonpos_ttm[0].total_assets_usd = Some(-2500.0);
    let nonpos_stats = compute_forensics(ForensicsInput {
        rows: &nonpos_ttm,
        issuer: IssuerClass::GeneralCorporate,
        cik: None,
        ..Default::default()
    });
    assert!(matches!(
        nonpos_stats
            .sloan_accruals
            .null_reason(IssuerClass::GeneralCorporate),
        Some(MetricNullReason::NotApplicableNegativeBase { .. })
    ));
}

#[test]
fn beneish_uses_m5_when_sgai_missing_and_returns_missing_xbrl_when_depi_missing() {
    let mut p = rec("2023-12-31", "FY");
    set(&mut p, |r| {
        r.revenue_usd = Some(1000.0);
        r.cogs_usd = Some(600.0);
        r.sga_usd = Some(150.0);
        r.net_income_usd = Some(80.0);
        r.ocf_usd = Some(100.0);
        r.accounts_receivable_usd = Some(120.0);
        r.current_assets_usd = Some(400.0);
        r.ppe_net_usd = Some(300.0);
        r.da_usd = Some(50.0);
        r.total_assets_usd = Some(1000.0);
        r.total_liabilities_usd = Some(400.0);
    });
    let mut t = rec("2024-12-31", "FY");
    set(&mut t, |r| {
        r.revenue_usd = Some(1200.0);
        r.cogs_usd = Some(750.0);
        r.sga_usd = Some(210.0);
        r.net_income_usd = Some(110.0);
        r.ocf_usd = Some(90.0);
        r.accounts_receivable_usd = Some(180.0);
        r.current_assets_usd = Some(500.0);
        r.ppe_net_usd = Some(320.0);
        r.da_usd = Some(55.0);
        r.total_assets_usd = Some(1200.0);
        r.total_liabilities_usd = Some(540.0);
    });

    // Full 8-variable M8
    let full = compute_beneish(&[&p, &t], IssuerClass::GeneralCorporate, None)
        .as_value()
        .unwrap()
        .clone();
    let c = &full.components;
    let expected_m8 = round4(
        -4.84
            + 0.920 * c.dsri.unwrap()
            + 0.528 * c.gmi.unwrap()
            + 0.404 * c.aqi.unwrap()
            + 0.892 * c.sgi.unwrap()
            + 0.115 * c.depi.unwrap()
            - 0.172 * c.sgai.unwrap()
            + 4.679 * c.tata.unwrap()
            - 0.327 * c.lvgi.unwrap(),
    );
    assert_eq!(full.m_score, Some(expected_m8));

    // Missing SGAI -> uses published 5-variable M5 (not zero-filled M8)
    let mut no_sga_t = t.clone();
    no_sga_t.sga_usd = None;
    let m5_res = compute_beneish(&[&p, &no_sga_t], IssuerClass::GeneralCorporate, None)
        .as_value()
        .unwrap()
        .clone();
    let expected_m5 = round4(
        -6.065
            + 0.823 * c.dsri.unwrap()
            + 0.906 * c.gmi.unwrap()
            + 0.593 * c.aqi.unwrap()
            + 0.717 * c.sgi.unwrap()
            + 0.107 * c.depi.unwrap(),
    );
    let zero_filled_m8 = round4(
        -4.84
            + 0.920 * c.dsri.unwrap()
            + 0.528 * c.gmi.unwrap()
            + 0.404 * c.aqi.unwrap()
            + 0.892 * c.sgi.unwrap()
            + 0.115 * c.depi.unwrap()
            + 4.679 * c.tata.unwrap()
            - 0.327 * c.lvgi.unwrap(),
    );
    assert_ne!(expected_m5, zero_filled_m8);
    assert_eq!(m5_res.m_score, Some(expected_m5));
    assert_eq!(m5_res.null_reason, None);
    assert_eq!(m5_res.missing_components, vec!["SGAI".to_string()]);

    // Missing DEPI (core ratio) -> m_score is None with MissingXbrl
    let mut no_da_t = t.clone();
    no_da_t.da_usd = None;
    let missing_depi = compute_beneish(&[&p, &no_da_t], IssuerClass::GeneralCorporate, None)
        .as_value()
        .unwrap()
        .clone();
    assert_eq!(missing_depi.m_score, None);
    assert!(matches!(
        missing_depi.null_reason,
        Some(MetricNullReason::MissingXbrl { ref missing_inputs })
            if missing_inputs.contains(&"DEPI".to_string())
    ));

    // Non-positive denominator on a core ratio (zero prior revenue) -> None / MissingXbrl
    let mut zero_rev_p = p;
    zero_rev_p.revenue_usd = Some(0.0);
    let nonpos_core = compute_beneish(&[&zero_rev_p, &t], IssuerClass::GeneralCorporate, None)
        .as_value()
        .unwrap()
        .clone();
    assert_eq!(nonpos_core.m_score, None);
    assert!(matches!(
        nonpos_core.null_reason,
        Some(MetricNullReason::MissingXbrl { ref missing_inputs })
            if missing_inputs.contains(&"SGI".to_string())
    ));
}

#[test]
fn piotroski_turnover_strips_net_cash_drag_while_preserving_operating_and_debt_bloat() {
    let base_pair = || {
        let mut p = rec("2024-12-31", "FY");
        let mut t = rec("2025-12-31", "FY");
        for r in [&mut p, &mut t] {
            set(r, |r| {
                r.net_income_usd = Some(20_000.0);
                r.ocf_usd = Some(25_000.0);
                r.cogs_usd = Some(15_000.0);
                r.current_assets_usd = Some(30_000.0);
                r.current_liabilities_usd = Some(10_000.0);
                r.total_liabilities_usd = Some(15_000.0);
                r.diluted_shares = Some(1_000.0);
            });
        }
        (p, t)
    };

    // 1. Net-cash compounder: revenue doubles (60B -> 120B), operating assets rise 40B -> 70B
    //    (operating turnover improves 1.50x -> 1.71x), while net cash surges 15B -> 90B so raw
    //    Rev/TA falls 1.09x -> 0.75x. Operating-asset turnover must recognize the improvement.
    let (mut p_nc, mut t_nc) = base_pair();
    p_nc.revenue_usd = Some(60_000.0);
    p_nc.cash_st_inv_usd = Some(25_000.0);
    p_nc.total_debt_usd = Some(10_000.0);
    p_nc.total_assets_usd = Some(55_000.0);
    t_nc.revenue_usd = Some(120_000.0);
    t_nc.cash_st_inv_usd = Some(100_000.0);
    t_nc.total_debt_usd = Some(10_000.0);
    t_nc.total_assets_usd = Some(160_000.0);
    let pio_nc = compute_piotroski(&[&p_nc, &t_nc], IssuerClass::GeneralCorporate, &[], None)
        .as_value()
        .expect("piotroski net cash")
        .clone();
    assert_eq!(
        pio_nc.components.turnover_improving,
        Some(true),
        "net-cash accumulation must not penalize improving operating asset turnover: {pio_nc:?}"
    );

    // 2. Genuine operating asset bloat on a net-cash issuer still fails turnover_improving.
    let mut t_bloat = t_nc;
    t_bloat.revenue_usd = Some(70_000.0);
    t_bloat.total_assets_usd = Some(170_000.0); // op_assets ~ 81.4B -> turnover 0.86x < 1.50x
    let pio_bloat = compute_piotroski(&[&p_nc, &t_bloat], IssuerClass::GeneralCorporate, &[], None)
        .as_value()
        .expect("piotroski operating bloat")
        .clone();
    assert_eq!(
        pio_bloat.components.turnover_improving,
        Some(false),
        "deteriorating operating asset turnover must remain false even with net cash: {pio_bloat:?}"
    );

    // 3. Debt-financed cash hoard (net debt: debt > cash) strips $0 and penalizes asset bloat.
    let (mut p_debt, mut t_debt) = base_pair();
    p_debt.revenue_usd = Some(100_000.0);
    p_debt.cash_st_inv_usd = Some(20_000.0);
    p_debt.total_debt_usd = Some(50_000.0);
    p_debt.total_assets_usd = Some(150_000.0);
    t_debt.revenue_usd = Some(100_000.0);
    t_debt.cash_st_inv_usd = Some(170_000.0);
    t_debt.total_debt_usd = Some(200_000.0);
    t_debt.total_assets_usd = Some(300_000.0);
    let pio_debt = compute_piotroski(&[&p_debt, &t_debt], IssuerClass::GeneralCorporate, &[], None)
        .as_value()
        .expect("piotroski debt-funded cash")
        .clone();
    assert_eq!(
        pio_debt.components.turnover_improving,
        Some(false),
        "debt-financed cash buildup must not receive net-cash turnover relief: {pio_debt:?}"
    );
}

#[test]
fn beneish_counterfactual_ablates_hypergrowth_tata_only_when_cash_backed_and_clean() {
    let mut p = rec("2024-12-31", "FY");
    set(&mut p, |r| {
        r.revenue_usd = Some(60_000.0);
        r.cogs_usd = Some(18_000.0); // GM 70%
        r.sga_usd = Some(6_000.0);
        r.net_income_usd = Some(30_000.0);
        r.ocf_usd = Some(28_000.0);
        r.capex_usd = Some(2_000.0);
        r.sbc_usd = Some(3_000.0);
        r.accounts_receivable_usd = Some(8_000.0);
        r.current_assets_usd = Some(45_000.0);
        r.ppe_net_usd = Some(10_000.0);
        r.da_usd = Some(2_000.0);
        r.total_assets_usd = Some(65_000.0);
        r.total_liabilities_usd = Some(22_000.0);
    });

    // High-SGI (2.0x) asset-light compounder with 80% OCF/NI cash conversion and positive post-SBC FCF,
    // whose tiny asset base produces high TATA = (80B - 64B) / 110B = 0.1455.
    let mut t = rec("2025-12-31", "FY");
    set(&mut t, |r| {
        r.revenue_usd = Some(120_000.0); // SGI = 2.0
        r.cogs_usd = Some(30_000.0); // GM 75% (GMI < 1.0)
        r.sga_usd = Some(10_000.0);
        r.net_income_usd = Some(80_000.0);
        r.ocf_usd = Some(64_000.0); // OCF/NI = 0.80 >= 0.70
        r.capex_usd = Some(4_000.0);
        r.sbc_usd = Some(5_000.0); // post-SBC FCF = 55B > 0
        r.accounts_receivable_usd = Some(18_000.0); // DSRI = 1.125 <= 1.46
        r.current_assets_usd = Some(80_000.0);
        r.ppe_net_usd = Some(15_000.0);
        r.da_usd = Some(3_000.0);
        r.total_assets_usd = Some(110_000.0);
        r.total_liabilities_usd = Some(35_000.0);
    });

    let clean = compute_beneish(&[&p, &t], IssuerClass::GeneralCorporate, None)
        .as_value()
        .expect("clean hypergrowth beneish")
        .clone();
    let m_raw = clean.m_score.expect("m_score");
    let sgi = clean.components.sgi.expect("sgi");
    let tata = clean.components.tata.expect("tata");
    let sgi_only_ex = round4(m_raw - 0.892 * (sgi - 1.25));
    let expected_ex = round4(m_raw - 0.892 * (sgi - 1.25) - 4.679 * (tata - 0.02));
    assert_eq!(
        clean.m_score_ex_hypergrowth,
        Some(expected_ex),
        "cash-backed hypergrowth compounder must ablate excess TATA above 0.02 in counterfactual"
    );
    assert!(
        expected_ex < sgi_only_ex && expected_ex <= -1.78,
        "TATA counterfactual ({expected_ex}) must sit below SGI-only ({sgi_only_ex}) and clear -1.78"
    );

    // Weak cash conversion (OCF/NI = 0.40 < 0.70) must NOT receive TATA ablation.
    let mut t_weak_ocf = t.clone();
    t_weak_ocf.ocf_usd = Some(32_000.0);
    let weak = compute_beneish(&[&p, &t_weak_ocf], IssuerClass::GeneralCorporate, None)
        .as_value()
        .expect("weak cash conversion beneish")
        .clone();
    let weak_m = weak.m_score.expect("weak m_score");
    assert_eq!(
        weak.m_score_ex_hypergrowth,
        Some(round4(weak_m - 0.892 * (sgi - 1.25))),
        "weak OCF/NI (0.40 < 0.70) must not receive TATA counterfactual ablation"
    );

    // Dirty DSRI (> 1.46) must NOT receive TATA ablation even with strong cash conversion.
    let mut t_dirty_dsri = t;
    t_dirty_dsri.accounts_receivable_usd = Some(26_000.0); // DSRI = 1.625 > 1.46
    let dirty = compute_beneish(&[&p, &t_dirty_dsri], IssuerClass::GeneralCorporate, None)
        .as_value()
        .expect("dirty dsri beneish")
        .clone();
    let dirty_m = dirty.m_score.expect("dirty m_score");
    assert_eq!(
        dirty.m_score_ex_hypergrowth,
        Some(round4(dirty_m - 0.892 * (sgi - 1.25))),
        "dirty DSRI (> 1.46) must block TATA counterfactual ablation"
    );
}
