use crate::db::repo::SecXbrlQuarterRecord;

use super::super::issuers::{IssuerClass, MetricValue};
use super::accruals::{compute_beneish, compute_sloan};
use super::balance_sheet::compute_piotroski;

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
    let rows = [t, p];
    let stats = compute_sloan(
        &rows.iter().collect::<Vec<_>>(),
        IssuerClass::GeneralCorporate,
        None,
    );
    assert!(
        matches!(stats, MetricValue::Unavailable { .. }),
        "negative avg TA must not yield a computed ratio: {stats:?}"
    );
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
