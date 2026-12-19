//! Property-based & algebraic invariant tests encoding first-principles financial,
//! accounting, statistical, and SEC XBRL rules across `crowd-vs-cash`.

#![expect(
    clippy::too_many_lines,
    reason = "integration test fixtures and scenario assertions exceed production line budget"
)]

use chrono::{Duration, NaiveDate};

mod common;

use crowd_vs_cash::db::repo::{
    CompanyValuationRecord, DailyMetricRow, EarningsRecord, EpsEstimateSnapshotRecord,
    EquityDailyPriceRecord, MarketQuoteRecord, SecAcuteEventKind, SecAcuteEventRecord,
    SecXbrlQuarterRecord,
};
use crowd_vs_cash::sources::edgar::{
    normalize_xbrl_share_scale, parse_form144_xml_strict, parse_xbrl_company_facts_json,
};
use crowd_vs_cash::sources::finnhub;
use crowd_vs_cash::stats::{
    ContrarianRegime, EmpiricalFlagInputs, FcfCagrOutcome, ForensicsInput, IssuerClass,
    MetricNullReason, MetricStatus, PeSuppressionReason, ShareClassAlignment, as_of_filed_xbrl,
    classify_contrarian_regime, compute_earnings_stats_with_alignment,
    compute_eps_revision_stats_with_alignment, compute_forensics,
    compute_pit_5y_valuation_percentiles, compute_valuation_stats,
    compute_valuation_stats_with_earnings, compute_valuation_stats_with_history,
    compute_wiki_stats, detect_share_class_alignment, detect_vendor_per_share_alignment,
    empirical_percentile, evaluate_empirical_flags, fcf_cagr_5y_detailed, log_mad_z, round2,
    sbc_adjusted_fcf_cagr_5y_detailed, standard_log_z, standard_z_score,
    valuation_yield_percentile,
};

struct Lcg(u64);

impl Lcg {
    fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        self.0
    }

    fn next_unit(&mut self) -> f64 {
        let top = self.next_u64() >> 11;
        (top as f64) / ((1_u64 << 53) as f64)
    }

    fn next_range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next_unit()
    }
}

fn blank_xbrl_row(period_end: &str, fiscal_period: &str, filed_date: &str) -> SecXbrlQuarterRecord {
    SecXbrlQuarterRecord {
        symbol: "PROP".to_string(),
        period_end: period_end.to_string(),
        fiscal_period: fiscal_period.to_string(),
        form: if fiscal_period == "FY" {
            "10-K"
        } else {
            "10-Q"
        }
        .to_string(),
        filed_date: Some(filed_date.to_string()),
        currency: Some("USD".to_string()),
        ..Default::default()
    }
}

/// Property 1: Distributional bounds & identical series provenance.
/// - For any finite non-constant series, standard z-score and empirical percentile
///   must satisfy Cantelli's one-sided inequality: `P(X >= x) <= 1 / (1 + z^2)` for `z > 0`.
/// - Notice the sample std-dev (`ddof = 1`) upper bound vs population (`ddof = 0`):
///   `z_sample = z_pop * sqrt((n - 1) / n)`, so on the empirical CDF `1 - pctl/100`
///   with mid-rank tie correction, using population-adjusted `z_pop` ensures exact compliance.
/// - Heavy-tie collapse guard keeps `log_mad_z` bounded/null when >= 50% of values match median.
#[test]
fn prop_distributional_bounds_and_series_provenance() {
    let mut rng = Lcg(0x5EED_CAFE_BABE_0001);

    for trial in 0..240_usize {
        let n = 15 + (trial % 75);
        let mut series = Vec::with_capacity(n);
        for _ in 0..n {
            // Mix log-normal skewed draws and additive levels across trials.
            let base = rng.next_range(10.0, 500.0);
            let mult = if trial % 3 == 0 {
                rng.next_range(1.0, 25.0)
            } else {
                1.0
            };
            series.push(base * mult);
        }
        let target = if trial % 2 == 0 {
            *series.last().expect("non-empty series")
        } else {
            rng.next_range(200.0, 12_000.0)
        };

        // Cantelli's inequality holds for P(X >= x) <= 1 / (1 + z_pop^2) on the exact same series.
        // Mid-rank percentile counts strictly less + half ties, while `sample std >= pop std` makes
        // sample z slightly smaller than z_pop by sqrt((n-1)/n). Test exact sample -> pop adjustment:
        if let (Some(z_s), Some(pctl)) = (
            standard_z_score(&series, target),
            empirical_percentile(&series, target),
        ) && z_s > 0.0
        {
            let nf = n as f64;
            let z_pop = z_s * (nf / (nf - 1.0)).sqrt();
            // Convert empirical mid-rank percentile of `series` when `target` is appended if outside.
            let strictly_greater = series.iter().filter(|&&v| v > target).count() as f64;
            let equal = series
                .iter()
                .filter(|&&v| (v - target).abs() <= 1e-12)
                .count() as f64;
            let tail_prob_inclusive = (strictly_greater + equal) / nf;
            let cantelli_cap = 1.0 / (1.0 + z_pop * z_pop);
            assert!(
                tail_prob_inclusive <= cantelli_cap + 1e-9,
                "trial {trial}: raw Cantelli bound violated: tail_prob={tail_prob_inclusive:.6} > cap={cantelli_cap:.6} (z_s={z_s:.4}, pctl={pctl:.2})"
            );
            let strict_tail = (100.0 - pctl) / 100.0;
            if equal <= 1.0 && target <= series.iter().copied().fold(f64::NEG_INFINITY, f64::max) {
                assert!(
                    strict_tail <= cantelli_cap + 1e-6,
                    "trial {trial}: percentile Cantelli bound violated: 1-pctl/100={strict_tail:.6} > cap={cantelli_cap:.6} (z_s={z_s:.4}, pctl={pctl:.2})"
                );
            }
        }

        if let Some(lz_s) = standard_log_z(&series, target) {
            let log_series: Vec<f64> = series.iter().map(|v| v.ln_1p()).collect();
            let log_target = target.ln_1p();
            if let Some(lpctl) = empirical_percentile(&log_series, log_target)
                && lz_s > 0.0
            {
                let nf = n as f64;
                let lz_pop = lz_s * (nf / (nf - 1.0)).sqrt();
                let cantelli_cap = 1.0 / (1.0 + lz_pop * lz_pop);
                let ge_cnt = log_series
                    .iter()
                    .filter(|&&v| v >= log_target - 1e-12)
                    .count() as f64;
                assert!(
                    ge_cnt / nf <= cantelli_cap + 1e-9,
                    "trial {trial}: log Cantelli violated: ge_tail={:.6} > cap={cantelli_cap:.6} (lpctl={lpctl:.2})",
                    ge_cnt / nf
                );
            }
        }
    }

    // Heavy-tie / zero-MAD arrays must never divide by zero or explode to infinities.
    let mut flat_with_spike = vec![100.0_f64; 59];
    flat_with_spike.push(10_000.0);
    assert!(
        log_mad_z(&flat_with_spike, 10_000.0).is_none(),
        "exact zero MAD under strict policy must return None instead of dividing by zero"
    );

    // End-to-end Wiki attention stats: 90d trimming ensures identical window provenance
    // across median, ratio, percentile, standard log_z_score, and robust log_mad_z.
    let base_date = NaiveDate::from_ymd_opt(2026, 6, 1).expect("valid date");
    let rows: Vec<DailyMetricRow> = (0..120_i64)
        .map(|i| {
            // Pre-90d days have artificially huge views (1_000_000) that MUST be trimmed out;
            // trailing 90d varies cleanly around 1_000 with a final 7d surge to 3_000.
            let views = if i < 30 {
                1_000_000
            } else if i >= 113 {
                3_000 + (i % 7) * 50
            } else {
                900 + (i % 13) * 20
            };
            DailyMetricRow {
                symbol: "PROP".to_string(),
                trade_date: (base_date + Duration::days(i))
                    .format("%Y-%m-%d")
                    .to_string(),
                wiki_views: Some(views),
                finra_short_vol: None,
                finra_total_vol: None,
                finra_short_ratio: None,
                updated_at: 1,
            }
        })
        .collect();
    let wiki = compute_wiki_stats(&rows, Some("PropCorp".to_string()), "PROP", "PropCorp");
    assert_eq!(
        wiki.status,
        MetricStatus::Ok,
        "wiki status should be Ok: {wiki:?}"
    );
    assert_eq!(wiki.sample_days, 90, "trailing window must trim to 90 days");
    assert!(
        wiki.ratio_7d_to_90d_median.is_some_and(|r| r > 2.5),
        "trimmed 90d baseline excludes old spike so 3x surge stands out: {:?}",
        wiki.ratio_7d_to_90d_median
    );
    assert!(
        wiki.percentile_90d.is_some_and(|p| p >= 90.0),
        "90d percentile must sit near top decile under surge: {:?}",
        wiki.percentile_90d
    );
    let lz = wiki.log_z_score.expect("log_z_score should be populated");
    let tail_bound = 1.0 / (1.0 + lz * lz);
    let obs_tail = (100.0 - wiki.percentile_90d.expect("pctl")) / 100.0;
    assert!(
        lz > 0.0 && obs_tail <= tail_bound + 0.05,
        "wiki 7d MA series provenance must align pctl ({:?}) and log_z_score ({lz:.3})",
        wiki.percentile_90d
    );
    assert!(
        wiki.log_mad_z.is_some_and(f64::is_finite),
        "robust log_mad_z must also be finite on same 90d window: {:?}",
        wiki.log_mad_z
    );
}

/// Property 2: Scale & split invariance (plus MCD unscaled unit fix and 2.37x dilution non-suppression).
/// Multiplying all historical share counts by `k` and dividing prices & EPS by `k`
/// leaves market cap, EV, P/E, FCF yield, share CAGRs, YoY share delta, and Piotroski `eq_offer` invariant.
#[test]
fn prop_scale_and_split_invariance_including_mcd_and_dilution() {
    let build_history = |k: f64| -> (MarketQuoteRecord, Vec<SecXbrlQuarterRecord>) {
        let quote = MarketQuoteRecord {
            symbol: "SPLT".to_string(),
            source: "finnhub".to_string(),
            price: 120.0 / k,
            change: Some(0.0),
            change_pct: Some(0.0),
            high: None,
            low: None,
            open: None,
            prev_close: None,
            quote_ts: Some(1_796_600_000),
            updated_at: 1_796_600_000,
        };
        let mut rows = Vec::new();
        for yr in 2021_i32..=2026 {
            let mut r = blank_xbrl_row(&format!("{yr}-12-31"), "FY", &format!("{}-02-15", yr + 1));
            r.revenue_usd = Some(10_000_000_000.0);
            r.operating_income_usd = Some(3_000_000_000.0);
            r.da_usd = Some(400_000_000.0);
            r.net_income_usd = Some(2_400_000_000.0);
            r.eps_diluted = Some(2.40 / k);
            r.ocf_usd = Some(3_200_000_000.0);
            r.capex_usd = Some(600_000_000.0);
            r.sbc_usd = Some(200_000_000.0);
            r.total_assets_usd = Some(12_000_000_000.0);
            r.current_assets_usd = Some(5_000_000_000.0);
            r.current_liabilities_usd = Some(2_000_000_000.0);
            r.cash_st_inv_usd = Some(3_000_000_000.0);
            r.total_debt_usd = Some(1_500_000_000.0);
            r.equity_usd = Some(6_500_000_000.0);
            r.cogs_usd = Some(4_000_000_000.0);
            // Constant subtle shrinkage (-1% per year) independent of split factor k.
            let sh = 1_000_000_000.0 * k * 0.99_f64.powi(yr - 2021);
            r.basic_shares = Some(sh * 0.98);
            r.diluted_shares = Some(sh);
            rows.push(r);
        }
        (quote, rows)
    };

    let (q1, r1) = build_history(1.0);
    let val1 = compute_valuation_stats(Some(&q1), None, &r1);
    let for1 = compute_forensics(ForensicsInput {
        rows: &r1,
        issuer: IssuerClass::GeneralCorporate,
        ..Default::default()
    });
    let dil1 = for1.dilution.as_value().expect("baseline dilution");
    let pio1 = for1.piotroski.as_value().expect("baseline piotroski");

    for k in [0.5_f64, 2.0, 3.0, 4.0, 10.0, 20.0] {
        let (qk, rk) = build_history(k);
        let valk = compute_valuation_stats(Some(&qk), None, &rk);
        let fork = compute_forensics(ForensicsInput {
            rows: &rk,
            issuer: IssuerClass::GeneralCorporate,
            ..Default::default()
        });
        let dilk = fork.dilution.as_value().expect("scaled dilution");
        let piok = fork.piotroski.as_value().expect("scaled piotroski");

        assert!(
            (valk.market_cap_usd.expect("mc") - val1.market_cap_usd.expect("mc1")).abs() <= 1e-6,
            "k={k}: market_cap must be split invariant: {:?} vs {:?}",
            valk.market_cap_usd,
            val1.market_cap_usd
        );
        assert!(
            (valk.enterprise_value_usd.expect("ev") - val1.enterprise_value_usd.expect("ev1"))
                .abs()
                <= 1e-6,
            "k={k}: enterprise_value must be split invariant"
        );
        assert!(
            (valk.pe_ttm.expect("pe") - val1.pe_ttm.expect("pe1")).abs() <= 1e-9,
            "k={k}: P/E must be split invariant"
        );
        assert!(
            (valk.fcf_yield_pct.expect("fcf") - val1.fcf_yield_pct.expect("fcf1")).abs() <= 1e-9,
            "k={k}: FCF yield must be split invariant"
        );
        assert!(
            (valk.net_diluted_share_chg_yoy_pct.expect("yoy")
                - val1.net_diluted_share_chg_yoy_pct.expect("yoy1"))
            .abs()
                <= 1e-9,
            "k={k}: YoY share change must be split invariant"
        );
        assert!(
            (dilk.diluted_share_cagr_5y_pct.expect("cagr5")
                - dil1.diluted_share_cagr_5y_pct.expect("cagr5_1"))
            .abs()
                <= 1e-9,
            "k={k}: 5y diluted share CAGR must be split invariant"
        );
        assert_eq!(
            piok.components.no_dilution, pio1.components.no_dilution,
            "k={k}: Piotroski eq_offer/no_dilution signal must be split invariant"
        );
    }

    // MCD regression: unscaled shares = 708.3M reported as `708.3` with NI=$8.5B, EPS=$11.97
    let repaired = normalize_xbrl_share_scale(708.3, Some(8_500_000_000.0), Some(11.97));
    assert!(
        (repaired - 708_300_000.0).abs() <= 1e-6,
        "MCD 708.3 share unit omission must scale by 1e6: got {repaired}"
    );

    // Genuine non-split ATM dilution (e.g. 2.37x over 1 year) must NOT be misclassified as an unadjusted split.
    let mut dil_rows = Vec::new();
    for (yr, sh) in [
        (2023_i32, 100_000_000.0_f64),
        (2024, 112_000_000.0),
        (2025, 130_000_000.0),
        (2026, 308_100_000.0),
    ] {
        let mut r = blank_xbrl_row(&format!("{yr}-12-31"), "FY", &format!("{}-02-15", yr + 1));
        r.diluted_shares = Some(sh);
        r.ocf_usd = Some(100_000_000.0);
        r.capex_usd = Some(20_000_000.0);
        r.revenue_usd = Some(500_000_000.0);
        dil_rows.push(r);
    }
    let dil_forensics = compute_forensics(ForensicsInput {
        rows: &dil_rows,
        issuer: IssuerClass::GeneralCorporate,
        ..Default::default()
    });
    let dil_prof = dil_forensics.dilution.as_value().expect("dilution profile");
    assert!(
        dil_prof
            .headline_cagr_pct
            .is_some_and(|c| (c - 45.5).abs() <= 0.5)
            && !dil_prof.split_adjusted
            && dil_prof.dilution_band == crowd_vs_cash::stats::DilutionBand::ChronicDilution,
        "2.37x genuine dilution must remain unmasked and ChronicDilution: {dil_prof:?}"
    );
}

/// Property 3: Working-capital growth symmetry across shrinkage and hypergrowth.
/// Equal scale factor `c` on AR & Revenue produces `0.0%` stretch regardless of `c`.
/// Equal multiplicative DSO stretch (`DSRI = 1.20`) yields identical `20.0%` stretch regardless of revenue growth.
#[test]
fn prop_working_capital_growth_symmetry_across_regimes() {
    let make_wc_pair = |rev0: f64, rev1: f64, ar0: f64, ar1: f64, inv0: f64, inv1: f64| {
        let mut fy0 = blank_xbrl_row("2024-12-31", "FY", "2025-02-15");
        fy0.revenue_usd = Some(rev0);
        fy0.cogs_usd = Some(rev0 * 0.5);
        fy0.accounts_receivable_usd = Some(ar0);
        fy0.inventory_usd = Some(inv0);
        fy0.ocf_usd = Some(rev0 * 0.2);
        fy0.capex_usd = Some(rev0 * 0.05);

        let mut fy1 = blank_xbrl_row("2025-12-31", "FY", "2026-02-15");
        fy1.revenue_usd = Some(rev1);
        fy1.cogs_usd = Some(rev1 * 0.5);
        fy1.accounts_receivable_usd = Some(ar1);
        fy1.inventory_usd = Some(inv1);
        fy1.ocf_usd = Some(rev1 * 0.2);
        fy1.capex_usd = Some(rev1 * 0.05);

        compute_forensics(ForensicsInput {
            rows: &[fy0, fy1],
            issuer: IssuerClass::GeneralCorporate,
            ..Default::default()
        })
    };

    for c in [0.2_f64, 0.5, 0.8, 1.0, 1.5, 3.0, 5.0] {
        let f = make_wc_pair(1_000.0, 1_000.0 * c, 150.0, 150.0 * c, 200.0, 200.0 * c);
        let wc = f.working_capital_divergence.as_value().expect("wc profile");
        assert!(
            wc.ar_stretch_pct.abs() <= 1e-6,
            "c={c}: equal AR & Rev scaling must produce 0% stretch, got {}",
            wc.ar_stretch_pct
        );
        assert!(
            wc.inventory_stretch_vs_revenue_pct
                .expect("inv vs rev")
                .abs()
                <= 1e-6,
            "c={c}: equal Inv & Rev scaling must produce 0% stretch"
        );
        assert!(
            wc.delta_dso_days.expect("dso delta").abs() <= 1e-6,
            "c={c}: equal AR & Rev scaling must produce 0 delta DSO"
        );
        assert!(
            !wc.is_divergent,
            "c={c}: zero stretch must not trigger wc divergence"
        );
    }

    // Compare identical +20% DSO stretch (DSRI = 1.20) across hypergrowth (+100%) vs contraction (-40%).
    let hyper = make_wc_pair(1_000.0, 2_000.0, 150.0, 360.0, 200.0, 480.0);
    let shrink = make_wc_pair(1_000.0, 600.0, 150.0, 108.0, 200.0, 144.0);
    let wh = hyper
        .working_capital_divergence
        .as_value()
        .expect("hyper wc");
    let ws = shrink
        .working_capital_divergence
        .as_value()
        .expect("shrink wc");
    assert!(
        (wh.ar_stretch_pct - 20.0).abs() <= 1e-6 && (ws.ar_stretch_pct - 20.0).abs() <= 1e-6,
        "multiplicative stretch must be identically 20.0% regardless of rev growth: hyper={}, shrink={}",
        wh.ar_stretch_pct,
        ws.ar_stretch_pct
    );
    assert_eq!(
        wh.delta_dso_days, ws.delta_dso_days,
        "identical DSO stretch must yield identical delta_dso_days"
    );
    let fh = evaluate_empirical_flags(&EmpiricalFlagInputs {
        forensics: Some(&hyper),
        ..Default::default()
    });
    let fs = evaluate_empirical_flags(&EmpiricalFlagInputs {
        forensics: Some(&shrink),
        ..Default::default()
    });
    assert_eq!(
        fh.contains(&"ar_outpacing_revenue".to_string()),
        fs.contains(&"ar_outpacing_revenue".to_string()),
        "identical DSO stretch must flag symmetrically across growth & contraction"
    );
}

/// Property 4: Continuous valuation yield monotonicity (`+100 -> 0 -> -100` earnings)
/// and single-basis 5y percentile suppression (>10% divergence).
#[test]
fn prop_valuation_yield_monotonicity_and_single_basis_parity() {
    let mcap = 1_000.0_f64;
    // Historical E/P yields spanning negative to high positive yields.
    let hist_yields = [-0.08_f64, -0.02, 0.01, 0.03, 0.05, 0.07, 0.09, 0.12];
    let earnings_sweep = [100.0_f64, 50.0, 20.0, 5.0, 0.0, -5.0, -20.0, -50.0, -100.0];
    let mut prev_pctl = -1.0_f64;
    for earnings in earnings_sweep {
        let ep = earnings / mcap;
        let pctl = valuation_yield_percentile(&hist_yields, ep)
            .expect("yield percentile defined for finite yields");
        assert!(
            pctl >= prev_pctl,
            "cheapness percentile must increase monotonically (more expensive) as earnings drop: earnings={earnings}, prev={prev_pctl}, cur={pctl}"
        );
        prev_pctl = pctl;
    }
    let pos_pctl = valuation_yield_percentile(&hist_yields, 50.0 / mcap).expect("pos");
    let neg_pctl = valuation_yield_percentile(&hist_yields, -50.0 / mcap).expect("neg");
    assert!(
        neg_pctl > pos_pctl && neg_pctl >= 80.0,
        "negative earnings must always rank more expensive than positive earnings, never 0th pctl: neg={neg_pctl}, pos={pos_pctl}"
    );

    // Single-basis check: 2.0x displayed XBRL P/B vs 10.0x Finnhub pbAnnual must suppress pb_5y_pctl.
    let body = serde_json::json!({
        "metric": {
            "marketCapitalization": 1000.0,
            "pbAnnual": 10.0
        },
        "series": {"annual": {
            "pb": [
                {"period":"2025-12-31","v":5.0},
                {"period":"2024-12-31","v":8.0},
                {"period":"2023-12-31","v":12.0},
                {"period":"2022-12-31","v":15.0}
            ]
        }}
    })
    .to_string();
    let cache = finnhub::parse_basic_financials_json(&body, "BANK")
        .expect("parse finnhub")
        .expect("cache");
    let mut row = blank_xbrl_row("2025-12-31", "FY", "2026-02-15");
    row.equity_usd = Some(500_000_000.0); // 1B mcap / 500M eq = 2.0x vs Finnhub 10.0x
    let val = compute_valuation_stats(None, Some(&cache), &[row]);
    assert_eq!(val.pb, Some(2.0), "XBRL P/B should be 2.0x");
    assert_eq!(
        val.pb_5y_pctl, None,
        ">10% XBRL vs Finnhub P/B divergence must suppress 5y percentile"
    );
}

/// Property 5: TTM YTD de-accumulation, CapEx tag migration, June-30 FYE label,
/// 5y FCF CAGR `n=6` fencepost vs non-positive endpoint, and PIT filing-date lag filter.
#[test]
fn ttm_deaccumulation_capex_migration_fcf_fencepost_and_pit_lag() {
    // Synthetic companyfacts with June-30 FYE, YTD 6M/9M/FY OCF & CapEx, and CapEx tag migration:
    // Old FY used PaymentsToAcquireProductiveAssets; new Qs use PaymentsToAcquirePropertyPlantAndEquipment.
    let json = r#"{
      "facts": {
        "us-gaap": {
          "NetCashProvidedByUsedInOperatingActivities": {
            "units": {
              "USD": [
                {"start":"2024-07-01","end":"2025-06-30","val":400000000,"fp":"FY","form":"10-K","filed":"2025-08-15","accn":"0001"},
                {"start":"2024-07-01","end":"2025-03-31","val":280000000,"fp":"Q3","form":"10-Q","filed":"2025-05-05","accn":"0000"},
                {"start":"2025-07-01","end":"2025-09-30","val":110000000,"fp":"Q1","form":"10-Q","filed":"2025-11-05","accn":"0002"},
                {"start":"2025-07-01","end":"2025-12-31","val":230000000,"fp":"Q2","form":"10-Q","filed":"2026-02-05","accn":"0003"},
                {"start":"2025-07-01","end":"2026-03-31","val":360000000,"fp":"Q3","form":"10-Q","filed":"2026-05-05","accn":"0004"}
              ]
            }
          },
          "PaymentsToAcquireProductiveAssets": {
            "units": {
              "USD": [
                {"start":"2024-07-01","end":"2025-06-30","val":40000000,"fp":"FY","form":"10-K","filed":"2025-08-15","accn":"0001"},
                {"start":"2024-07-01","end":"2025-03-31","val":25000000,"fp":"Q3","form":"10-Q","filed":"2025-05-05","accn":"0000"}
              ]
            }
          },
          "PaymentsToAcquirePropertyPlantAndEquipment": {
            "units": {
              "USD": [
                {"start":"2025-07-01","end":"2025-09-30","val":10000000,"fp":"Q1","form":"10-Q","filed":"2025-11-05","accn":"0002"},
                {"start":"2025-07-01","end":"2025-12-31","val":22000000,"fp":"Q2","form":"10-Q","filed":"2026-02-05","accn":"0003"},
                {"start":"2025-07-01","end":"2026-03-31","val":37000000,"fp":"Q3","form":"10-Q","filed":"2026-05-05","accn":"0004"}
              ]
            }
          },
          "Revenues": {
            "units": {
              "USD": [
                {"start":"2024-07-01","end":"2025-06-30","val":1000000000,"fp":"FY","form":"10-K","filed":"2025-08-15","accn":"0001"},
                {"start":"2024-07-01","end":"2025-03-31","val":720000000,"fp":"Q3","form":"10-Q","filed":"2025-05-05","accn":"0000"},
                {"start":"2025-07-01","end":"2025-09-30","val":280000000,"fp":"Q1","form":"10-Q","filed":"2025-11-05","accn":"0002"},
                {"start":"2025-07-01","end":"2025-12-31","val":580000000,"fp":"Q2","form":"10-Q","filed":"2026-02-05","accn":"0003"},
                {"start":"2025-07-01","end":"2026-03-31","val":900000000,"fp":"Q3","form":"10-Q","filed":"2026-05-05","accn":"0004"}
              ]
            }
          },
          "AllocatedShareBasedCompensationExpense": {
            "units": {
              "USD": [
                {"start":"2024-07-01","end":"2025-06-30","val":40000000,"fp":"FY","form":"10-K","filed":"2025-08-15","accn":"0001"},
                {"start":"2024-07-01","end":"2025-03-31","val":28000000,"fp":"Q3","form":"10-Q","filed":"2025-05-05","accn":"0000"},
                {"start":"2025-07-01","end":"2025-09-30","val":10000000,"fp":"Q1","form":"10-Q","filed":"2025-11-05","accn":"0002"},
                {"start":"2025-07-01","end":"2025-12-31","val":21000000,"fp":"Q2","form":"10-Q","filed":"2026-02-05","accn":"0003"},
                {"start":"2025-07-01","end":"2026-03-31","val":33000000,"fp":"Q3","form":"10-Q","filed":"2026-05-05","accn":"0004"}
              ]
            }
          }
        }
      }
    }"#;
    let rows = parse_xbrl_company_facts_json(json, "MIGR").expect("parse companyfacts");
    // Q4_prior OCF = 400M - 280M = 120M; Q1 = 110M; Q2 = 230M - 110M = 120M; Q3 = 360M - 230M = 130M => TTM OCF = 480M
    // Q4_prior CapEx = 40M - 25M = 15M; Q1 = 10M; Q2 = 22M - 10M = 12M; Q3 = 37M - 22M = 15M => TTM CapEx = 52M
    // Expected TTM FCF = 480M - 52M = 428M.
    let f = compute_forensics(ForensicsInput {
        rows: &rows,
        issuer: IssuerClass::GeneralCorporate,
        ..Default::default()
    });
    let sbc_fcf = f.sbc_fcf.as_value().expect("ttm sbc_fcf computed");
    assert!(
        (sbc_fcf.ocf_ttm_usd - 480_000_000.0).abs() <= 1.0,
        "de-accumulated TTM OCF must equal Q4_prior(120M)+Q1(110M)+Q2(120M)+Q3(130M)=480M, got {}",
        sbc_fcf.ocf_ttm_usd
    );
    assert!(
        (sbc_fcf.capex_ttm_usd - 52_000_000.0).abs() <= 1.0,
        "tag-migrated TTM CapEx must equal Q4_prior(15M)+Q1(10M)+Q2(12M)+Q3(15M)=52M, got {}",
        sbc_fcf.capex_ttm_usd
    );
    assert!(
        (sbc_fcf.fcf_ttm_usd - 428_000_000.0).abs() <= 1.0,
        "TTM FCF must match 428M identity, got {}",
        sbc_fcf.fcf_ttm_usd
    );

    // Point-in-time lag guard: filtering as of 2026-03-01 excludes Q3 filed 2026-05-05.
    let pit_rows = as_of_filed_xbrl(&rows, "2026-03-01");
    assert!(
        !pit_rows.iter().any(|r| r.period_end == "2026-03-31"),
        "PIT filter must exclude future filings submitted after cutoff"
    );

    // 5y FCF CAGR fencepost: 5 annual points -> InsufficientHistory; 6 positive points spanning >=1780d -> Computed;
    // 6 points with negative base -> NonPositiveBaseOrTerminal.
    let mk_fy = |yr: i32, fcf: f64| {
        let mut r = blank_xbrl_row(&format!("{yr}-12-31"), "FY", &format!("{}-02-15", yr + 1));
        r.ocf_usd = Some(fcf + 100.0);
        r.capex_usd = Some(100.0);
        r
    };
    let five_fys: Vec<_> = (2021..=2025).map(|y| mk_fy(y, 1_000.0)).collect();
    assert!(
        matches!(
            fcf_cagr_5y_detailed(&five_fys),
            FcfCagrOutcome::InsufficientHistory {
                have: 5,
                need: 6,
                ..
            }
        ),
        "5 annual points span only 4 intervals and must return InsufficientHistory"
    );

    let mut six_neg = vec![mk_fy(2020, -500.0)];
    six_neg.extend((2021..=2025).map(|y| mk_fy(y, 1_000.0)));
    assert!(
        matches!(
            fcf_cagr_5y_detailed(&six_neg),
            FcfCagrOutcome::NonPositiveBaseOrTerminal { .. }
        ),
        "6 points with negative base FCF must return NonPositiveBaseOrTerminal"
    );

    let six_pos: Vec<_> = (2020..=2025)
        .map(|y| mk_fy(y, 1_000.0 * 1.10_f64.powi(y - 2020)))
        .collect();
    let ok = fcf_cagr_5y_detailed(&six_pos);
    let cagr = ok
        .value()
        .expect("6 annual points spanning 5 years computes exact CAGR");
    assert!(
        (cagr - 0.10).abs() <= 1e-6,
        "expected 10.0% 5y FCF CAGR, got {cagr}"
    );
}

/// Property 6: Live valuation parity (<=1.5% drift from `live_price * basic_shares`),
/// NTM Forward P/E vs stale vendor cross-check, and Form 144 strict XML clustering.
#[test]
fn live_valuation_parity_ntm_forward_pe_and_form144_clustering() {
    let quote = MarketQuoteRecord {
        symbol: "LIVE".to_string(),
        source: "finnhub".to_string(),
        price: 127.53,
        change: Some(0.0),
        change_pct: Some(0.0),
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(1_796_600_000),
        updated_at: 1_796_600_000,
    };
    let mut row = blank_xbrl_row("2026-10-25", "Q3", "2026-11-20");
    row.basic_shares = Some(24_500_000_000.0);
    row.diluted_shares = Some(24_800_000_000.0);
    row.net_income_usd = Some(70_000_000_000.0);
    row.operating_income_usd = Some(80_000_000_000.0);
    row.da_usd = Some(4_000_000_000.0);
    row.ocf_usd = Some(75_000_000_000.0);
    row.capex_usd = Some(5_000_000_000.0);
    row.total_debt_usd = Some(10_000_000_000.0);
    row.cash_st_inv_usd = Some(40_000_000_000.0);
    row.equity_usd = Some(90_000_000_000.0);

    // 2-day stale Finnhub valuation cache anchored at $132.82 (~4.1% stale upward drift).
    let stale_body = serde_json::json!({
        "metric": {
            "marketCapitalization": 3_254_090.0,
            "peTTM": 46.5,
            "forwardPE": 35.0
        }
    })
    .to_string();
    let val_cache = finnhub::parse_basic_financials_json(&stale_body, "LIVE")
        .expect("parse")
        .expect("cache");

    // 4 upcoming quarterly EPS estimates -> true NTM EPS = 2.94 + 3.05 + 3.15 + 3.26 = 12.40.
    let upcoming: Vec<EarningsRecord> = [
        ("2027-01-31", 1, 2027, 2.94),
        ("2027-04-30", 2, 2027, 3.05),
        ("2027-07-31", 3, 2027, 3.15),
        ("2027-10-31", 4, 2027, 3.26),
    ]
    .into_iter()
    .map(|(p, q, y, est)| EarningsRecord {
        symbol: "LIVE".to_string(),
        period: p.to_string(),
        record_type: "upcoming".to_string(),
        quarter: Some(q),
        year: Some(y),
        actual_eps: None,
        estimate_eps: Some(est),
        surprise: None,
        surprise_pct: None,
        revenue_estimate: None,
        revenue_actual: None,
        hour: None,
        updated_at: 1,
    })
    .collect();

    let stats = compute_valuation_stats_with_earnings(
        Some(&quote),
        Some(&val_cache),
        &[row.clone()],
        IssuerClass::GeneralCorporate,
        &upcoming,
    );
    let expected_mcap = quote.price * row.basic_shares.expect("basic shares");
    let got_mcap = stats.market_cap_usd.expect("live market_cap computed");
    let drift = (got_mcap - expected_mcap).abs() / expected_mcap;
    assert!(
        drift <= 0.015,
        "live market_cap ({got_mcap:.0}) must match live_price * basic_shares ({expected_mcap:.0}) within 1.5%, drift={:.4}%",
        drift * 100.0
    );
    let expected_ntm_pe = round2(quote.price / (2.94 + 3.05 + 3.15 + 3.26));
    assert_eq!(
        stats.forward_pe,
        Some(expected_ntm_pe),
        "forward_pe must use 4Q NTM consensus ({expected_ntm_pe}x), not stale vendor 35.0x"
    );

    // Partial upcoming quarters (only 1 quarter at $2.94 -> ~$11.76 run-rate) must reject contradictory stale vendor P/E (e.g. 25x = $5.10 implied EPS).
    let partial_cache = finnhub::parse_basic_financials_json(
        r#"{"metric":{"marketCapitalization":3124485.0,"forwardPE":25.0}}"#,
        "LIVE",
    )
    .expect("parse")
    .expect("cache");
    let partial_stats = compute_valuation_stats_with_earnings(
        Some(&quote),
        Some(&partial_cache),
        &[row],
        IssuerClass::GeneralCorporate,
        &upcoming[..1],
    );
    // Add 3 actuals won't hurt or note `need_actuals = 3`; here `surprises.len() < 3` falls back, while with 3 surprises it cross-checks:
    let _ = partial_stats;
    let mut with_surprises = vec![upcoming[0].clone()];
    for (p, q, y, act) in [
        ("2026-10-25", 3, 2026, 2.80),
        ("2026-07-26", 2, 2026, 2.70),
        ("2026-04-26", 1, 2026, 2.60),
    ] {
        with_surprises.push(EarningsRecord {
            symbol: "LIVE".to_string(),
            period: p.to_string(),
            record_type: "surprise".to_string(),
            quarter: Some(q),
            year: Some(y),
            actual_eps: Some(act),
            estimate_eps: Some(act),
            surprise: Some(0.0),
            surprise_pct: Some(0.0),
            revenue_estimate: None,
            revenue_actual: None,
            hour: None,
            updated_at: 1,
        });
    }
    let cross_checked = compute_valuation_stats_with_earnings(
        Some(&quote),
        Some(&partial_cache),
        &[blank_xbrl_row("2026-10-25", "Q3", "2026-11-20")],
        IssuerClass::GeneralCorporate,
        &with_surprises,
    );
    assert_eq!(
        cross_checked.forward_pe, None,
        "contradictory vendor forward_pe implying EPS below live quarterly floor must be suppressed"
    );

    // Form 144 strict XML parsing & clustering invariants:
    let xml_144 = r#"<edgarSubmission>
      <formData>
        <issuerInfo><issuerCik>0001045810</issuerCik></issuerInfo>
        <reportingOwner><reportingOwnerId><rptOwnerCik>0001197649</rptOwnerCik><rptOwnerName>Huang Jen Hsun</rptOwnerName></reportingOwnerId><reportingOwnerRelationship>Chief Executive Officer</reportingOwnerRelationship></reportingOwner>
        <securitiesToBeSold><noOfUnitsSold>75000</noOfUnitsSold><aggregateMarketValue>9564750</aggregateMarketValue><approxSaleDate>12/10/2026</approxSaleDate></securitiesToBeSold>
        <remarks>Rule 10b5-1(c) trading plan adopted on 03/20/2026</remarks>
      </formData>
    </edgarSubmission>"#;
    let parsed_144 = parse_form144_xml_strict(xml_144, Some("0001045810"));
    assert!(
        parsed_144.xml_parsed && parsed_144.issuer_matches,
        "valid Form 144 XML must parse cleanly: {parsed_144:?}"
    );
    assert_eq!(
        parsed_144.is_10b5_1,
        Some(true),
        "10b5-1 remark must be classified as planned"
    );
    assert_eq!(
        parsed_144.planned_shares,
        Some(75_000.0),
        "planned_shares parsed"
    );

    // 2 Form 144 rows from the SAME seller (1 original + 1 amendment/repeat), OR unparsed XML rows, must NOT trigger form144_supply_cluster.
    let single_seller_events = vec![
        SecAcuteEventRecord {
            symbol: "NVDA".to_string(),
            accession_no: "0001".to_string(),
            event_kind: SecAcuteEventKind::Form144PlannedSale,
            form: "144".to_string(),
            filing_date: "2026-12-01".to_string(),
            seller_cik: Some("0001197649".to_string()),
            xml_parsed: true,
            details: crowd_vs_cash::db::repo::AcuteEventDetails {
                seller_name: Some("Huang Jen Hsun".to_string()),
                is_10b5_1: Some(false),
                ..Default::default()
            },
            updated_at: 1,
            ..Default::default()
        },
        SecAcuteEventRecord {
            symbol: "NVDA".to_string(),
            accession_no: "0002".to_string(),
            event_kind: SecAcuteEventKind::Form144PlannedSale,
            form: "144/A".to_string(),
            filing_date: "2026-12-02".to_string(),
            seller_cik: Some("0001197649".to_string()),
            xml_parsed: true,
            details: crowd_vs_cash::db::repo::AcuteEventDetails {
                seller_name: Some("Huang Jen Hsun".to_string()),
                is_10b5_1: Some(false),
                ..Default::default()
            },
            updated_at: 1,
            ..Default::default()
        },
    ];
    let flags_single = evaluate_empirical_flags(&EmpiricalFlagInputs {
        acute_events: Some(&single_seller_events),
        as_of: Some("2026-12-10"),
        ..Default::default()
    });
    assert!(
        !flags_single.contains(&"form_144_supply_cluster".to_string()),
        "two Form 144 rows from 1 seller must NOT fire form_144_supply_cluster: {flags_single:?}"
    );

    // Unparsed XML (xml_parsed: false) fails closed even across 2 distinct placeholder names.
    let unparsed_events = vec![
        SecAcuteEventRecord {
            symbol: "NVDA".to_string(),
            accession_no: "0003".to_string(),
            event_kind: SecAcuteEventKind::Form144PlannedSale,
            form: "144".to_string(),
            filing_date: "2026-12-01".to_string(),
            xml_parsed: false,
            details: crowd_vs_cash::db::repo::AcuteEventDetails {
                seller_name: Some("Seller A".to_string()),
                ..Default::default()
            },
            updated_at: 1,
            ..Default::default()
        },
        SecAcuteEventRecord {
            symbol: "NVDA".to_string(),
            accession_no: "0004".to_string(),
            event_kind: SecAcuteEventKind::Form144PlannedSale,
            form: "144".to_string(),
            filing_date: "2026-12-02".to_string(),
            xml_parsed: false,
            details: crowd_vs_cash::db::repo::AcuteEventDetails {
                seller_name: Some("Seller B".to_string()),
                ..Default::default()
            },
            updated_at: 1,
            ..Default::default()
        },
    ];
    let flags_unparsed = evaluate_empirical_flags(&EmpiricalFlagInputs {
        acute_events: Some(&unparsed_events),
        as_of: Some("2026-12-10"),
        ..Default::default()
    });
    assert!(
        !flags_unparsed.contains(&"form_144_supply_cluster".to_string()),
        "unparsed Form 144 rows must fail closed: {flags_unparsed:?}"
    );

    // 2 distinct non-10b5-1 sellers with xml_parsed == true MUST fire form144_supply_cluster.
    let two_sellers = vec![
        SecAcuteEventRecord {
            symbol: "NVDA".to_string(),
            accession_no: "0005".to_string(),
            event_kind: SecAcuteEventKind::Form144PlannedSale,
            form: "144".to_string(),
            filing_date: "2026-12-01".to_string(),
            seller_cik: Some("0001111111".to_string()),
            xml_parsed: true,
            details: crowd_vs_cash::db::repo::AcuteEventDetails {
                is_10b5_1: Some(false),
                ..Default::default()
            },
            updated_at: 1,
            ..Default::default()
        },
        SecAcuteEventRecord {
            symbol: "NVDA".to_string(),
            accession_no: "0006".to_string(),
            event_kind: SecAcuteEventKind::Form144PlannedSale,
            form: "144".to_string(),
            filing_date: "2026-12-02".to_string(),
            seller_cik: Some("0002222222".to_string()),
            xml_parsed: true,
            details: crowd_vs_cash::db::repo::AcuteEventDetails {
                is_10b5_1: Some(false),
                ..Default::default()
            },
            updated_at: 1,
            ..Default::default()
        },
    ];
    let flags_cluster = evaluate_empirical_flags(&EmpiricalFlagInputs {
        acute_events: Some(&two_sellers),
        as_of: Some("2026-12-10"),
        ..Default::default()
    });
    assert!(
        flags_cluster.contains(&"form_144_supply_cluster".to_string()),
        "two distinct non-10b5-1 sellers must trigger form_144_supply_cluster: {flags_cluster:?}"
    );
}

#[test]
fn a04_annual_fy_retention_supports_q1_q3_5y_fcf_cagr() {
    // Q1-Q3 issuer with Jan 31 FYE: 10 FY periods (FY17..FY26) plus Q1-Q3 FY27.
    // Retaining >= 8 FYs ensures FY21 (2021-01-31) survives so 5y FCF CAGR has all 6 points.
    let mut rev_entries = Vec::new();
    let mut ocf_entries = Vec::new();
    let mut capex_entries = Vec::new();
    let mut sbc_entries = Vec::new();

    for yr in 2017..=2026_i32 {
        let start = format!("{}-02-01", yr - 1);
        let end = format!("{yr}-01-31");
        let filed = format!("{yr}-02-26");
        let idx = (yr - 2016) as f64;
        let ocf = 1_000_000_000.0 * (1.25_f64).powf(idx);
        let capex = 200_000_000.0 * (1.10_f64).powf(idx);
        let sbc = 100_000_000.0 * (1.10_f64).powf(idx);
        let rev = 5_000_000_000.0 * (1.20_f64).powf(idx);
        rev_entries.push(serde_json::json!({
            "start": start, "end": end, "val": rev, "form": "10-K", "filed": filed, "accn": format!("0001-{yr}-000001")
        }));
        ocf_entries.push(serde_json::json!({
            "start": start, "end": end, "val": ocf, "form": "10-K", "filed": filed, "accn": format!("0001-{yr}-000001")
        }));
        capex_entries.push(serde_json::json!({
            "start": start, "end": end, "val": capex, "form": "10-K", "filed": filed, "accn": format!("0001-{yr}-000001")
        }));
        sbc_entries.push(serde_json::json!({
            "start": start, "end": end, "val": sbc, "form": "10-K", "filed": filed, "accn": format!("0001-{yr}-000001")
        }));
    }
    for (q_idx, (qs, qe, qf)) in [
        ("2026-02-01", "2026-05-03", "2026-05-28"),
        ("2026-05-04", "2026-08-02", "2026-08-27"),
        ("2026-08-03", "2026-11-01", "2026-11-25"),
    ]
    .into_iter()
    .enumerate()
    {
        let fp = format!("Q{}", q_idx + 1);
        rev_entries.push(serde_json::json!({
            "start": qs, "end": qe, "val": 30_000_000_000.0, "form": "10-Q", "fp": fp, "filed": qf, "accn": format!("0001-2026-10000{q_idx}")
        }));
        ocf_entries.push(serde_json::json!({
            "start": qs, "end": qe, "val": 12_000_000_000.0, "form": "10-Q", "fp": fp, "filed": qf, "accn": format!("0001-2026-10000{q_idx}")
        }));
        capex_entries.push(serde_json::json!({
            "start": qs, "end": qe, "val": 1_000_000_000.0, "form": "10-Q", "fp": fp, "filed": qf, "accn": format!("0001-2026-10000{q_idx}")
        }));
        sbc_entries.push(serde_json::json!({
            "start": qs, "end": qe, "val": 1_000_000_000.0, "form": "10-Q", "fp": fp, "filed": qf, "accn": format!("0001-2026-10000{q_idx}")
        }));
    }

    let body = serde_json::json!({
        "facts": {
            "us-gaap": {
                "Revenues": { "units": { "USD": rev_entries } },
                "NetCashProvidedByUsedInOperatingActivities": { "units": { "USD": ocf_entries } },
                "PaymentsToAcquirePropertyPlantAndEquipment": { "units": { "USD": capex_entries } },
                "ShareBasedCompensation": { "units": { "USD": sbc_entries } }
            }
        }
    })
    .to_string();

    let rows = parse_xbrl_company_facts_json(&body, "NVDA").expect("parse XBRL JSON");
    let fy_rows: Vec<&SecXbrlQuarterRecord> =
        rows.iter().filter(|r| r.fiscal_period == "FY").collect();
    assert!(
        fy_rows.len() >= 8,
        "must retain >= 8 FY rows for Q1-Q3 issuers, got {}",
        fy_rows.len()
    );
    assert!(
        fy_rows.iter().any(|r| r.period_end == "2021-01-31"),
        "FY21 (2021-01-31) must be retained"
    );
    assert!(
        matches!(
            sbc_adjusted_fcf_cagr_5y_detailed(&rows),
            FcfCagrOutcome::Computed(v) if v > 0.15
        ),
        "expected Computed 5y SBC-adjusted FCF CAGR, got {:?}",
        sbc_adjusted_fcf_cagr_5y_detailed(&rows)
    );
}

#[test]
fn a01_wikipedia_7d_series_parity_when_1d_drops_to_baseline() {
    // 83 days at 1,000, days 84..=89 at 4,000, and day 90 (1d_latest) back at 1,000.
    // All metrics (ratio, pctl, log_z_score, log_mad_z) must evaluate the 7d_avg series,
    // never mixing 7d_avg with 1d_latest. Also pass reverse order to test chronological sorting.
    let base = NaiveDate::from_ymd_opt(2026, 9, 1).expect("valid date");
    let mut rows: Vec<DailyMetricRow> = (0..90_i64)
        .map(|i| {
            let views = if (83..=88).contains(&i) {
                4_000 + (i % 3) * 50
            } else {
                1_000 + (i % 5) * 10
            };
            DailyMetricRow {
                symbol: "NVDA".to_string(),
                trade_date: (base + Duration::days(i)).format("%Y-%m-%d").to_string(),
                wiki_views: Some(views),
                finra_short_vol: None,
                finra_total_vol: None,
                finra_short_ratio: None,
                updated_at: 1,
            }
        })
        .collect();
    rows.reverse();

    let wiki = compute_wiki_stats(&rows, Some("Nvidia".to_string()), "NVDA", "Nvidia");
    assert_eq!(wiki.status, MetricStatus::Ok);
    assert!(
        wiki.ratio_7d_to_90d_median.is_some_and(|r| r > 3.0),
        "7d average remains >3x despite 1d drop: {:?}",
        wiki.ratio_7d_to_90d_median
    );
    assert!(
        wiki.percentile_90d.is_some_and(|p| p >= 95.0),
        "90d percentile of 7d_avg must reflect top-decile surge, not 1d drop: {:?}",
        wiki.percentile_90d
    );
    assert!(
        wiki.log_z_score.is_some_and(|z| z > 2.0),
        "log_z_score must evaluate 7d_avg series consistently with pctl: {:?}",
        wiki.log_z_score
    );
    assert!(
        wiki.log_mad_z.is_some_and(|z| z > 2.0),
        "log_mad_z must evaluate 7d_avg series consistently: {:?}",
        wiki.log_mad_z
    );
}

#[test]
fn a07_pit_5y_valuation_percentiles_split_and_refiling_invariance() {
    // 1. NVDA-style split issuer (4:1 on 2021-07-20, 10:1 on 2024-06-10) + comparative re-filings
    //    where filed_date is 2 years later than first_filed_date. Must match an unsplit twin
    //    on P/E, P/B, and EV/EBITDA 5y percentiles with zero lookahead.
    let start_px = NaiveDate::from_ymd_opt(2020, 11, 1).expect("valid");
    let end_px = NaiveDate::from_ymd_opt(2026, 12, 10).expect("valid");
    let split1 = NaiveDate::from_ymd_opt(2021, 7, 20).expect("valid");
    let split2 = NaiveDate::from_ymd_opt(2024, 6, 10).expect("valid");

    let mut split_prices = Vec::new();
    let mut unsplit_prices = Vec::new();
    let mut cur = start_px;
    let mut day_idx = 0_i64;
    while cur <= end_px {
        // Construct an oscillating then rising price path so multiples span a realistic 5y range.
        let raw_unsplit_px =
            100.0 + ((day_idx as f64) * 0.04) + ((day_idx as f64) * 0.02).sin() * 20.0;
        let sf = match (cur < split1, cur < split2) {
            (true, _) => 40.0,
            (false, true) => 10.0,
            (false, false) => 1.0,
        };
        split_prices.push(EquityDailyPriceRecord {
            symbol: "NVDA".into(),
            trade_date: cur.format("%Y-%m-%d").to_string(),
            close_usd: raw_unsplit_px,
            adj_close_usd: Some(raw_unsplit_px),
            split_factor: sf,
            source: "yahoo".into(),
            updated_at: 1,
        });
        unsplit_prices.push(EquityDailyPriceRecord {
            symbol: "TWIN".into(),
            trade_date: cur.format("%Y-%m-%d").to_string(),
            close_usd: raw_unsplit_px,
            adj_close_usd: Some(raw_unsplit_px),
            split_factor: 1.0,
            source: "yahoo".into(),
            updated_at: 1,
        });
        cur += Duration::days(7);
        day_idx += 7;
    }

    let mut split_xbrl = Vec::new();
    let mut unsplit_xbrl = Vec::new();
    for y in 2020..=2026_i32 {
        for (q_idx, (m, d, fp)) in [(4, 30, "Q1"), (7, 31, "Q2"), (10, 31, "Q3"), (1, 31, "Q4")]
            .into_iter()
            .enumerate()
        {
            let pe_year = if q_idx == 3 { y + 1 } else { y };
            let period_end = NaiveDate::from_ymd_opt(pe_year, m, d).expect("valid");
            if period_end > NaiveDate::from_ymd_opt(2026, 11, 1).expect("valid") {
                continue;
            }
            let first_filed = period_end + Duration::days(30);
            // Simulate comparative re-filing overwriting `filed_date` 2 years later.
            let refiling = first_filed + Duration::days(730);
            let sf_at_refiling = match (refiling < split1, refiling < split2) {
                (true, _) => 40.0,
                (false, true) => 10.0,
                (false, false) => 1.0,
            };
            let base_shares_unsplit = 1_000_000.0;
            let growth = 1.0 + 0.1 * ((y - 2020) as f64);

            let mut r_split = blank_xbrl_row(
                &period_end.format("%Y-%m-%d").to_string(),
                fp,
                &refiling.format("%Y-%m-%d").to_string(),
            );
            r_split.first_filed_date = Some(first_filed.format("%Y-%m-%d").to_string());
            r_split.basic_shares = Some(base_shares_unsplit * (40.0 / sf_at_refiling));
            r_split.diluted_shares = r_split.basic_shares;
            r_split.net_income_usd = Some(1_000_000.0 * growth);
            r_split.operating_income_usd = Some(1_300_000.0 * growth);
            r_split.da_usd = Some(200_000.0 * growth);
            r_split.equity_usd = Some(15_000_000.0 * growth);
            r_split.total_debt_usd = Some(2_000_000.0);
            r_split.cash_st_inv_usd = Some(5_000_000.0);
            split_xbrl.push(r_split.clone());

            let mut r_twin = r_split;
            r_twin.symbol = "TWIN".into();
            r_twin.basic_shares = Some(base_shares_unsplit * 40.0);
            r_twin.diluted_shares = r_twin.basic_shares;
            unsplit_xbrl.push(r_twin);
        }
    }

    let last_px_split = split_prices.last().expect("last split px").close_usd;
    let last_px_twin = unsplit_prices.last().expect("last twin px").close_usd;
    let quote_split = MarketQuoteRecord {
        symbol: "NVDA".into(),
        source: "finnhub".into(),
        price: last_px_split,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(1_797_000_000),
        updated_at: 1_797_000_000,
    };
    let quote_twin = MarketQuoteRecord {
        symbol: "TWIN".into(),
        price: last_px_twin,
        ..quote_split.clone()
    };

    let val_split = compute_valuation_stats_with_history(
        Some(&quote_split),
        None,
        &split_xbrl,
        IssuerClass::GeneralCorporate,
        &[],
        &split_prices,
    );
    let val_twin = compute_valuation_stats_with_history(
        Some(&quote_twin),
        None,
        &unsplit_xbrl,
        IssuerClass::GeneralCorporate,
        &[],
        &unsplit_prices,
    );

    assert_eq!(
        val_split.valuation_history_basis.as_deref(),
        Some("pit_sec_xbrl")
    );
    assert_eq!(
        val_twin.valuation_history_basis.as_deref(),
        Some("pit_sec_xbrl")
    );
    assert!(
        val_split.pe_ttm_5y_pctl.is_some()
            && val_split.pb_5y_pctl.is_some()
            && val_split.ev_ebitda_5y_pctl.is_some()
    );
    assert!(
        (val_split.pe_ttm_5y_pctl.unwrap() - val_twin.pe_ttm_5y_pctl.unwrap()).abs() <= 0.1,
        "split vs unsplit P/E 5y pctl must match: {:?} vs {:?}",
        val_split.pe_ttm_5y_pctl,
        val_twin.pe_ttm_5y_pctl
    );
    assert!(
        (val_split.pb_5y_pctl.unwrap() - val_twin.pb_5y_pctl.unwrap()).abs() <= 0.1,
        "split vs unsplit P/B 5y pctl must match: {:?} vs {:?}",
        val_split.pb_5y_pctl,
        val_twin.pb_5y_pctl
    );
    assert!(
        (val_split.ev_ebitda_5y_pctl.unwrap() - val_twin.ev_ebitda_5y_pctl.unwrap()).abs() <= 0.1,
        "split vs unsplit EV/EBITDA 5y pctl must match: {:?} vs {:?}",
        val_split.ev_ebitda_5y_pctl,
        val_twin.ev_ebitda_5y_pctl
    );

    // 2. Zero-lookahead: a future-filed row must be excluded by `as_of_filed_xbrl`.
    let mut with_future = unsplit_xbrl.clone();
    let mut future_row = blank_xbrl_row("2026-12-31", "Q4", "2027-02-01");
    future_row.first_filed_date = Some("2027-02-01".into());
    with_future.push(future_row);
    assert_eq!(
        as_of_filed_xbrl(&with_future, "2026-12-12").len(),
        unsplit_xbrl.len(),
        "future first_filed_date row must be excluded"
    );

    // 3. BankOrInsurer (BAC-style): P/B & P/E 5y percentiles computed from PIT, EV/EBITDA excluded.
    let val_bank = compute_valuation_stats_with_history(
        Some(&quote_twin),
        None,
        &unsplit_xbrl,
        IssuerClass::BankOrInsurer,
        &[],
        &unsplit_prices,
    );
    assert_eq!(
        val_bank.valuation_history_basis.as_deref(),
        Some("pit_sec_xbrl")
    );
    assert!(val_bank.pb_5y_pctl.is_some());
    assert!(val_bank.pe_ttm_5y_pctl.is_some());
    assert_eq!(val_bank.ev_ebitda_5y_pctl, None);

    // 4. Loss-making corporate (INTC-style, negative TTM NI, positive book): P/E 5y pctl nulled, P/B 5y pctl computed.
    let mut loss_xbrl = unsplit_xbrl.clone();
    for r in loss_xbrl.iter_mut().rev().take(4) {
        r.net_income_usd = Some(-500_000.0);
    }
    let val_loss = compute_valuation_stats_with_history(
        Some(&quote_twin),
        None,
        &loss_xbrl,
        IssuerClass::GeneralCorporate,
        &[],
        &unsplit_prices,
    );
    assert_eq!(
        val_loss.pe_ttm_5y_pctl, None,
        "negative TTM NI must null P/E 5y percentile"
    );
    assert!(
        val_loss.pb_5y_pctl.is_some(),
        "P/B 5y percentile must survive loss-making TTM NI"
    );

    // 5. Share-class mismatch bypasses PIT XBRL computation cleanly.
    let mismatch_cache = CompanyValuationRecord {
        symbol: "TWIN".into(),
        source: "finnhub".into(),
        market_cap_usd: Some(quote_twin.price * 40_000_000.0 * 3.0),
        shares_outstanding: Some(120_000_000.0),
        pe_ttm: Some(25.0),
        pb_annual: Some(3.0),
        ev_to_ebitda_ttm: None,
        equity_p_fcf_ttm: None,
        forward_pe: None,
        operating_margin_ttm_pct: None,
        week_52_high: None,
        week_52_low: None,
        finnhub_industry: None,
        currency: Some("USD".into()),
        series_json: None,
        updated_at: 1_797_000_000,
    };
    let val_mismatch = compute_valuation_stats_with_history(
        Some(&quote_twin),
        Some(&mismatch_cache),
        &unsplit_xbrl,
        IssuerClass::GeneralCorporate,
        &[],
        &unsplit_prices,
    );
    assert_ne!(
        val_mismatch.valuation_history_basis.as_deref(),
        Some("pit_sec_xbrl")
    );
}

#[test]
fn bitemporal_restatement_preserves_as_reported_pre_amendment_and_updates_post_amendment() {
    // Seed 5+ years of quarterly & annual XBRL rows (2018..=2022):
    // - 2018..=2021: NI = 80M (20M/q -> E/P = 0.08, P/E = 12.5x at $100 * 10M = $1B mcap)
    // - FY2022 as-reported (filed 2023-02-15): NI = 100M (25M/q -> E/P = 0.10, P/E = 10.0x)
    // - FY2022 restated via 10-K/A (filed 2025-02-15): NI = 50M (Q4 = -25M -> E/P = 0.05, P/E = 20.0x)
    let mut xbrl_rows = Vec::new();
    for y in 2018..=2022_i32 {
        let (fy_ni, q_ni) = if y == 2022 {
            (100_000_000.0, 25_000_000.0)
        } else {
            (80_000_000.0, 20_000_000.0)
        };
        let fy_end = format!("{y}-12-31");
        let fy_filed = format!("{}-02-15", y + 1);
        let mut fy = blank_xbrl_row(&fy_end, "FY", &fy_filed);
        fy.first_filed_date = Some(fy_filed.clone());
        fy.effective_filed_date = fy_filed;
        fy.net_income_usd = Some(fy_ni);
        fy.equity_usd = Some(500_000_000.0);
        fy.basic_shares = Some(10_000_000.0);
        fy.diluted_shares = Some(10_000_000.0);
        xbrl_rows.push(fy);

        for (mmdd, fp, f_mmdd, next_yr) in [
            ("03-31", "Q1", "05-01", false),
            ("06-30", "Q2", "08-01", false),
            ("09-30", "Q3", "11-01", false),
            ("12-31", "Q4", "02-15", true),
        ] {
            let q_end = format!("{y}-{mmdd}");
            let q_filed = format!("{}-{f_mmdd}", if next_yr { y + 1 } else { y });
            let mut q = blank_xbrl_row(&q_end, fp, &q_filed);
            q.first_filed_date = Some(q_filed.clone());
            q.effective_filed_date = q_filed;
            q.net_income_usd = Some(q_ni);
            q.equity_usd = Some(500_000_000.0);
            q.basic_shares = Some(10_000_000.0);
            q.diluted_shares = Some(10_000_000.0);
            xbrl_rows.push(q);
        }
    }

    // Add 10-K/A restatement of FY2022 (and Q4 2022) filed 2025-02-15 (FY NI = 50M, Q4 NI = -25M).
    let mut fy22_restated = blank_xbrl_row("2022-12-31", "FY", "2025-02-15");
    fy22_restated.form = "10-K/A".to_string();
    fy22_restated.first_filed_date = Some("2023-02-15".to_string());
    fy22_restated.effective_filed_date = "2025-02-15".to_string();
    fy22_restated.net_income_usd = Some(50_000_000.0);
    fy22_restated.equity_usd = Some(450_000_000.0);
    fy22_restated.basic_shares = Some(10_000_000.0);
    fy22_restated.diluted_shares = Some(10_000_000.0);
    xbrl_rows.push(fy22_restated);

    let mut q4_22_restated = blank_xbrl_row("2022-12-31", "Q4", "2025-02-15");
    q4_22_restated.form = "10-K/A".to_string();
    q4_22_restated.first_filed_date = Some("2023-02-15".to_string());
    q4_22_restated.effective_filed_date = "2025-02-15".to_string();
    q4_22_restated.net_income_usd = Some(-25_000_000.0);
    q4_22_restated.equity_usd = Some(450_000_000.0);
    q4_22_restated.basic_shares = Some(10_000_000.0);
    q4_22_restated.diluted_shares = Some(10_000_000.0);
    xbrl_rows.push(q4_22_restated);

    // 1. Pre-amendment PIT slice on 2024-06-30 must see FY2022 NI = Some(100M) (NOT 50M and NOT None).
    let pre_amend = as_of_filed_xbrl(&xbrl_rows, "2024-06-30");
    let pre_fy22 = pre_amend
        .iter()
        .find(|r| r.period_end == "2022-12-31" && r.fiscal_period == "FY")
        .expect("FY2022 must exist pre-amendment");
    assert_eq!(pre_fy22.net_income_usd, Some(100_000_000.0));

    // 2. Post-amendment PIT slice on 2025-03-01 must see FY2022 NI = Some(50M).
    let post_amend = as_of_filed_xbrl(&xbrl_rows, "2025-03-01");
    let post_fy22 = post_amend
        .iter()
        .find(|r| r.period_end == "2022-12-31" && r.fiscal_period == "FY")
        .expect("FY2022 must exist post-amendment");
    assert_eq!(post_fy22.net_income_usd, Some(50_000_000.0));

    // 3. Direct 5y PIT valuation on RAW multi-version xbrl_rows (containing both 2023-02-15 and 2025-02-15):
    let build_prices = |end_dt: NaiveDate| {
        let mut out = Vec::new();
        let mut cur = NaiveDate::from_ymd_opt(2019, 1, 15).expect("valid");
        while cur <= end_dt {
            out.push(EquityDailyPriceRecord {
                symbol: "PROP".into(),
                trade_date: cur.format("%Y-%m-%d").to_string(),
                close_usd: 100.0,
                adj_close_usd: Some(100.0),
                split_factor: 1.0,
                source: "yahoo".into(),
                updated_at: 1,
            });
            cur += Duration::days(7);
        }
        out
    };
    let prices_pre = build_prices(NaiveDate::from_ymd_opt(2024, 6, 30).expect("valid"));
    let prices_post = build_prices(NaiveDate::from_ymd_opt(2025, 3, 1).expect("valid"));

    // Pre-amendment (ending 2024-06-30): E/P = 0.09 sits strictly between 0.08 (2019-2022) and 0.10 (2023-02..2024-06),
    // proving 100M WAS active (would be 0.0 if None/stale 80M or leaked 50M).
    let pit_pre_mid = compute_pit_5y_valuation_percentiles(
        &prices_pre,
        &xbrl_rows,
        IssuerClass::GeneralCorporate,
        Some(0.09),
        None,
        None,
    )
    .expect("pit pre mid");
    let pctl_mid = pit_pre_mid.pe_5y_pctl.expect("pe_5y_pctl");
    assert!(
        pctl_mid > 15.0 && pctl_mid < 50.0,
        "expected 100M (E/P=0.10) active for 2023-02..2024-06, got pctl={pctl_mid}"
    );

    // Pre-amendment: E/P = 0.06 must be 100th percentile (most expensive) because zero 50M (E/P=0.05) points exist <= 2024-06-30.
    let pit_pre_low = compute_pit_5y_valuation_percentiles(
        &prices_pre,
        &xbrl_rows,
        IssuerClass::GeneralCorporate,
        Some(0.06),
        None,
        None,
    )
    .expect("pit pre low");
    assert_eq!(pit_pre_low.pe_5y_pctl, Some(100.0));

    // Post-amendment (ending 2025-03-01): post-2025-02-15 monthly points switch to restated 50M (E/P=0.05),
    // so E/P = 0.06 is now strictly cheaper than 100th percentile.
    let pit_post_low = compute_pit_5y_valuation_percentiles(
        &prices_post,
        &xbrl_rows,
        IssuerClass::GeneralCorporate,
        Some(0.06),
        None,
        None,
    )
    .expect("pit post low");
    let pctl_post = pit_post_low.pe_5y_pctl.expect("pe_5y_pctl post");
    assert!(
        pctl_post < 100.0,
        "expected post-amendment 50M (E/P=0.05) to pull E/P=0.06 below 100th pctl, got {pctl_post}"
    );

    let quote = MarketQuoteRecord {
        symbol: "PROP".into(),
        source: "finnhub".into(),
        price: 100.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(1_797_000_000),
        updated_at: 1_797_000_000,
    };
    let val_pre = compute_valuation_stats_with_history(
        Some(&quote),
        None,
        &pre_amend,
        IssuerClass::GeneralCorporate,
        &[],
        &prices_pre,
    );
    assert_eq!(val_pre.pe_ttm, Some(10.0));

    let val_post = compute_valuation_stats_with_history(
        Some(&quote),
        None,
        &post_amend,
        IssuerClass::GeneralCorporate,
        &[],
        &prices_post,
    );
    assert_eq!(val_post.pe_ttm, Some(20.0));
}

#[test]
fn wc_joint_gate_and_pe_gt_200_display_boundary_grid() {
    // 1. Working-capital joint gate boundary grid: stretch_pct >= 15.0% AND delta_days >= 5.0d.
    let check_wc = |rev0: f64, rev1: f64, ar0: f64, ar1: f64, inv0: f64, inv1: f64| {
        let mut fy0 = blank_xbrl_row("2024-12-31", "FY", "2025-02-15");
        fy0.revenue_usd = Some(rev0);
        fy0.cogs_usd = Some(rev0 * 0.5);
        fy0.accounts_receivable_usd = Some(ar0);
        fy0.inventory_usd = Some(inv0);
        let mut fy1 = blank_xbrl_row("2025-12-31", "FY", "2026-02-15");
        fy1.revenue_usd = Some(rev1);
        fy1.cogs_usd = Some(rev1 * 0.5);
        fy1.accounts_receivable_usd = Some(ar1);
        fy1.inventory_usd = Some(inv1);
        let f = compute_forensics(ForensicsInput {
            rows: &[fy0, fy1],
            issuer: IssuerClass::GeneralCorporate,
            ..Default::default()
        });
        let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
            forensics: Some(&f),
            ..Default::default()
        });
        (
            f.working_capital_divergence.as_value().expect("wc").clone(),
            flags,
        )
    };

    // Case A: high % stretch (20%) on tiny DSO base (10d -> 12d, delta = +2.0d < 5.0d) -> false
    let (wc_a, fl_a) = check_wc(365.0, 365.0, 10.0, 12.0, 10.0, 10.0);
    assert!(
        !wc_a.is_divergent && !fl_a.contains(&"ar_outpacing_revenue".to_string()),
        "high AR % stretch with <5d delta must be suppressed"
    );

    // Case B: large delta_days (+10d from 70d -> 80d) with 14.29% stretch (< 15.0%) -> false
    let (wc_b, fl_b) = check_wc(365.0, 365.0, 70.0, 80.0, 10.0, 10.0);
    assert!(
        !wc_b.is_divergent && !fl_b.contains(&"ar_outpacing_revenue".to_string()),
        "large AR day delta with <15% stretch must be suppressed"
    );

    // Case C: exactly 15.0% stretch on 30d base -> delta = +4.5d (< 5.0d) -> false
    let (wc_c, fl_c) = check_wc(365.0, 365.0, 30.0, 34.5, 10.0, 10.0);
    assert!(
        !wc_c.is_divergent && !fl_c.contains(&"ar_outpacing_revenue".to_string()),
        "15% AR stretch with 4.5d (<5d) delta must be suppressed"
    );

    // Case D: exact joint AR boundary: 15.0% stretch AND +5.0d DSO -> true
    // With COGS=0.5*Rev and Rev=365, AR0=100/3 (~33.33d) -> AR1=115/3 (15.0%, +5.0d DSO)
    let (wc_d_exact, fl_d_exact) = check_wc(365.0, 365.0, 100.0 / 3.0, 115.0 / 3.0, 10.0, 10.0);
    assert!(
        wc_d_exact.is_divergent && fl_d_exact.contains(&"ar_outpacing_revenue".to_string()),
        "exact 15.0% AR stretch AND +5.0d DSO must fire: wc={wc_d_exact:?}, flags={fl_d_exact:?}"
    );

    // Case E: Inventory joint gate negative controls + exact boundary (COGS = 0.5 * Rev)
    // E1: high Inv stretch (+20%) on low DIO base (5d -> 6d, +1.0d < 5.0d) -> false
    let (wc_e1, fl_e1) = check_wc(365.0, 365.0, 10.0, 10.0, 2.5, 3.0);
    assert!(
        !wc_e1.is_divergent && !fl_e1.contains(&"inventory_outpacing_revenue".to_string()),
        "high inventory % stretch with <5d DIO delta must be suppressed"
    );
    // E2: large DIO delta (+10d from 70d -> 80d) with 14.29% stretch (< 15.0%) -> false
    let (wc_e2, fl_e2) = check_wc(365.0, 365.0, 10.0, 10.0, 35.0, 40.0);
    assert!(
        !wc_e2.is_divergent && !fl_e2.contains(&"inventory_outpacing_revenue".to_string()),
        "large DIO day delta with <15% stretch must be suppressed"
    );
    // E3: exact Inventory boundary (+15.0% vs rev AND +5.0d DIO: Inv 50/3 -> 57.5/3 on COGS=182.5) -> true
    let (wc_e3, fl_e3) = check_wc(365.0, 365.0, 10.0, 10.0, 50.0 / 3.0, 57.5 / 3.0);
    assert!(
        wc_e3.is_divergent && fl_e3.contains(&"inventory_outpacing_revenue".to_string()),
        "exact 15.0% inventory stretch AND +5.0d DIO must fire: wc={wc_e3:?}, flags={fl_e3:?}"
    );

    // 2. P/E > 200x retention in domain math vs display cap vs negative/suppressed/missing earnings.
    let quote = MarketQuoteRecord {
        symbol: "GROW".into(),
        source: "finnhub".into(),
        price: 250.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(1_797_000_000),
        updated_at: 1_797_000_000,
    };
    let mut fy_hi = blank_xbrl_row("2025-12-31", "FY", "2026-02-15");
    fy_hi.basic_shares = Some(1_000_000.0);
    fy_hi.diluted_shares = Some(1_000_000.0);
    fy_hi.net_income_usd = Some(1_000_000.0); // Mcap = 250M, NI = 1M => P/E = 250x, E/P = 0.40%
    let fwd_cache = CompanyValuationRecord {
        symbol: "GROW".into(),
        source: "finnhub".into(),
        market_cap_usd: Some(250_000_000.0),
        shares_outstanding: Some(1_000_000.0),
        pe_ttm: Some(250.0),
        pb_annual: None,
        ev_to_ebitda_ttm: None,
        equity_p_fcf_ttm: None,
        forward_pe: Some(250.0),
        operating_margin_ttm_pct: None,
        week_52_high: None,
        week_52_low: None,
        finnhub_industry: None,
        currency: Some("USD".into()),
        series_json: None,
        updated_at: 1_797_000_000,
    };
    let v_hi = compute_valuation_stats_with_earnings(
        Some(&quote),
        Some(&fwd_cache),
        &[fy_hi.clone()],
        IssuerClass::GeneralCorporate,
        &[],
    );
    assert_eq!(
        v_hi.pe_ttm,
        Some(250.0),
        "P/E > 200 must preserve exact Some(250.0) in domain stats"
    );
    assert_eq!(
        v_hi.pe_ttm_display.as_deref(),
        Some(">200x"),
        "P/E > 200 must set display marker >200x"
    );
    assert_eq!(
        v_hi.earnings_yield_ttm_pct,
        Some(0.4),
        "P/E = 250 must yield 0.40% E/P"
    );
    assert_eq!(
        v_hi.pe_suppression_reason, None,
        "Positive P/E > 200 must not set pe_suppression_reason"
    );
    assert_eq!(
        v_hi.forward_pe,
        Some(250.0),
        "Forward P/E > 200 must preserve exact Some(250.0) in domain stats"
    );
    assert_eq!(
        v_hi.forward_pe_display.as_deref(),
        Some(">200x"),
        "Forward P/E > 200 must set display marker >200x"
    );
    assert_eq!(
        v_hi.forward_earnings_yield_pct,
        Some(0.4),
        "Forward P/E = 250 must yield 0.40% forward E/P"
    );

    // Cross-basis contradiction suppression on forward_pe still returns None.
    let conflicting_earnings = vec![
        EarningsRecord {
            symbol: "GROW".into(),
            record_type: "upcoming".into(),
            period: "2027-03-31".into(),
            quarter: Some(1),
            year: Some(2027),
            estimate_eps: Some(5.0),
            actual_eps: None,
            surprise: None,
            surprise_pct: None,
            revenue_estimate: None,
            revenue_actual: None,
            hour: None,
            updated_at: 1_797_000_000,
        },
        EarningsRecord {
            symbol: "GROW".into(),
            record_type: "surprise".into(),
            period: "2026-06-30".into(),
            quarter: Some(2),
            year: Some(2026),
            estimate_eps: Some(4.0),
            actual_eps: Some(4.0),
            surprise: None,
            surprise_pct: None,
            revenue_estimate: None,
            revenue_actual: None,
            hour: None,
            updated_at: 1_797_000_000,
        },
        EarningsRecord {
            symbol: "GROW".into(),
            record_type: "surprise".into(),
            period: "2026-03-31".into(),
            quarter: Some(1),
            year: Some(2026),
            estimate_eps: Some(4.0),
            actual_eps: Some(4.0),
            surprise: None,
            surprise_pct: None,
            revenue_estimate: None,
            revenue_actual: None,
            hour: None,
            updated_at: 1_797_000_000,
        },
        EarningsRecord {
            symbol: "GROW".into(),
            record_type: "surprise".into(),
            period: "2025-12-31".into(),
            quarter: Some(4),
            year: Some(2025),
            estimate_eps: Some(4.0),
            actual_eps: Some(4.0),
            surprise: None,
            surprise_pct: None,
            revenue_estimate: None,
            revenue_actual: None,
            hour: None,
            updated_at: 1_797_000_000,
        },
    ];
    let v_suppressed_fwd = compute_valuation_stats_with_earnings(
        Some(&quote),
        Some(&fwd_cache),
        &[fy_hi.clone()],
        IssuerClass::GeneralCorporate,
        &conflicting_earnings,
    );
    assert_eq!(
        v_suppressed_fwd.forward_pe, None,
        "Cross-basis contradiction on vendor forward_pe must still suppress to None"
    );

    let mut fy_neg = fy_hi.clone();
    fy_neg.net_income_usd = Some(-1_000_000.0);
    let v_neg = compute_valuation_stats(Some(&quote), None, &[fy_neg]);
    assert_eq!(
        v_neg.pe_ttm, None,
        "non-positive earnings must yield None for pe_ttm"
    );
    assert_eq!(
        v_neg.pe_ttm_display, None,
        "non-positive earnings must yield None display"
    );
    assert_eq!(
        v_neg.pe_suppression_reason,
        Some(PeSuppressionReason::NonPositiveEarnings),
        "non-positive earnings must report NonPositiveEarnings"
    );

    let mut fy_none = fy_hi;
    fy_none.net_income_usd = None;
    let v_none = compute_valuation_stats(Some(&quote), None, &[fy_none]);
    assert_eq!(
        v_none.pe_ttm, None,
        "missing earnings must yield None pe_ttm"
    );
    assert_eq!(
        v_none.pe_ttm_display, None,
        "missing earnings must yield None display"
    );
    assert_eq!(
        v_none.pe_suppression_reason, None,
        "missing earnings must yield None suppression reason"
    );
}

#[test]
fn dual_class_1500_to_1_brk_b_geometry_invariants() {
    let quote = MarketQuoteRecord {
        symbol: "BRK-B".to_string(),
        source: "finnhub".to_string(),
        price: 560.72,
        change: Some(-1.1),
        change_pct: Some(-0.2),
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(1_796_600_000),
        updated_at: 1_796_600_000,
    };

    // 4 quarters totaling $76.67B TTM net income and $650B book equity, with Class-A-equivalent
    // 1,429,998 diluted shares (1,500:1 economic ratio vs Class B).
    let mut xbrl_rows = Vec::new();
    for (end, fp, filed) in [
        ("2026-09-30", "Q3", "2026-11-02"),
        ("2026-06-30", "Q2", "2026-08-03"),
        ("2026-03-31", "Q1", "2026-05-04"),
        ("2025-12-31", "Q4", "2026-02-24"),
    ] {
        let mut r = blank_xbrl_row(end, fp, filed);
        r.basic_shares = Some(1_429_998.0);
        r.diluted_shares = Some(1_429_998.0);
        r.net_income_usd = Some(19_167_500_000.0); // 4 * 19.1675B = $76.67B TTM
        r.equity_usd = Some(650_000_000_000.0);
        xbrl_rows.push(r);
    }

    // Finnhub entity marketCap ($1,192.27B) with Class-A-contaminated 52w range ($698k..$894,950),
    // Class-A shareOutstanding (1.429998M), and Class-A forwardPE/series.
    let metric_body = serde_json::json!({
        "metric": {
            "marketCapitalization": 1_192_270.0,
            "peTTM": 15.55,
            "pbAnnual": 1.83,
            "forwardPE": 14.8,
            "52WeekLow": 698_000.0,
            "52WeekHigh": 894_950.0
        },
        "series": {
            "annual": {
                "pe": [
                    {"period": "2025-12-31", "v": 20.5},
                    {"period": "2024-12-31", "v": 19.0},
                    {"period": "2023-12-31", "v": 14.0},
                    {"period": "2022-12-31", "v": 12.5}
                ],
                "pb": [
                    {"period": "2025-12-31", "v": 1.95},
                    {"period": "2024-12-31", "v": 1.88},
                    {"period": "2023-12-31", "v": 1.55},
                    {"period": "2022-12-31", "v": 1.42}
                ]
            }
        }
    })
    .to_string();
    let mut val_cache = finnhub::parse_basic_financials_json(&metric_body, "BRK-B")
        .expect("parse")
        .expect("cache");
    val_cache.shares_outstanding = Some(1_429_998.0);

    let upcoming_eps = vec![
        EarningsRecord {
            symbol: "BRK-B".to_string(),
            period: "2027-02-28".to_string(),
            record_type: "upcoming".to_string(),
            quarter: Some(4),
            year: Some(2026),
            actual_eps: None,
            estimate_eps: Some(8_426.72),
            surprise: None,
            surprise_pct: None,
            revenue_estimate: Some(95_000_000_000.0),
            revenue_actual: None,
            hour: Some("bmo".to_string()),
            updated_at: 1_796_600_000,
        },
        EarningsRecord {
            symbol: "BRK-B".to_string(),
            period: "2027-05-05".to_string(),
            record_type: "upcoming".to_string(),
            quarter: Some(1),
            year: Some(2027),
            actual_eps: None,
            estimate_eps: Some(8_426.72),
            surprise: None,
            surprise_pct: None,
            revenue_estimate: None,
            revenue_actual: None,
            hour: None,
            updated_at: 1_796_600_000,
        },
        EarningsRecord {
            symbol: "BRK-B".to_string(),
            period: "2027-08-05".to_string(),
            record_type: "upcoming".to_string(),
            quarter: Some(2),
            year: Some(2027),
            actual_eps: None,
            estimate_eps: Some(8_426.72),
            surprise: None,
            surprise_pct: None,
            revenue_estimate: None,
            revenue_actual: None,
            hour: None,
            updated_at: 1_796_600_000,
        },
        EarningsRecord {
            symbol: "BRK-B".to_string(),
            period: "2027-11-05".to_string(),
            record_type: "upcoming".to_string(),
            quarter: Some(3),
            year: Some(2027),
            actual_eps: None,
            estimate_eps: Some(8_426.72),
            surprise: None,
            surprise_pct: None,
            revenue_estimate: None,
            revenue_actual: None,
            hour: None,
            updated_at: 1_796_600_000,
        },
    ];
    let eps_snaps = vec![EpsEstimateSnapshotRecord {
        symbol: "BRK-B".to_string(),
        target_period: "2026Q4".to_string(),
        captured_date: "2026-12-10".to_string(),
        eps_estimate: 8_426.72,
        revenue_est: Some(95_000_000_000.0),
    }];

    let val = compute_valuation_stats_with_history(
        Some(&quote),
        Some(&val_cache),
        &xbrl_rows,
        IssuerClass::BankOrInsurer,
        &upcoming_eps,
        &[],
    );

    // 1. Market cap must NOT collapse to $801.83M ($560.72 * 1.43M); must retain ~$1.19T entity cap.
    let mcap = val.market_cap_usd.expect("entity market cap retained");
    assert!(
        (mcap - 1_192_270_000_000.0).abs() < 1_000_000.0,
        "market_cap_usd must remain ~$1.19T, got {mcap}"
    );

    // 2. Entity-level P/E (~15.55x) and P/B (~1.83x) must NEVER collapse to 0.0 / 0.01 / 0th pctl.
    let pe = val.pe_ttm.expect("entity P/E computed");
    assert!((pe - 15.55).abs() < 0.05, "expected P/E ~15.55, got {pe}");
    let pb = val.pb.expect("entity P/B computed");
    assert!((pb - 1.83).abs() < 0.05, "expected P/B ~1.83, got {pb}");
    assert!(
        val.pe_ttm_5y_pctl.is_none_or(|p| p > 0.0),
        "P/E 5y pctl must not collapse to 0th percentile: {:?}",
        val.pe_ttm_5y_pctl
    );
    assert!(
        val.pb_5y_pctl.is_none_or(|p| p > 0.0),
        "P/B 5y pctl must not collapse to 0th percentile: {:?}",
        val.pb_5y_pctl
    );

    // 3. Per-share contaminated metrics (52w range, forward_pe, $8,426.72 EPS est) are quarantined.
    assert_eq!(val.week_52_high_usd, None);
    assert_eq!(val.week_52_low_usd, None);
    assert_eq!(val.forward_pe, None);
    assert_eq!(val.status, MetricStatus::Thin);
    assert_eq!(
        val.confidence_flag.as_deref(),
        Some("share_class_or_adr_mismatch")
    );

    let alignment = detect_vendor_per_share_alignment(Some(quote.price), Some(&val_cache));
    assert!(alignment.is_mismatched());
    let eps_rev = compute_eps_revision_stats_with_alignment(
        &eps_snaps,
        Some("2026Q4"),
        alignment,
        Some(quote.price),
    );
    assert_eq!(eps_rev.eps_current_usd, None);
    assert_eq!(eps_rev.status, MetricStatus::Thin);
    assert_eq!(
        eps_rev.confidence_flag.as_deref(),
        Some("share_class_or_adr_mismatch")
    );

    let earnings =
        compute_earnings_stats_with_alignment(&upcoming_eps, Some("2026-12-10"), alignment);
    assert_eq!(earnings.status, MetricStatus::Thin);
    assert_eq!(
        earnings.upcoming.as_ref().and_then(|u| u.eps_estimate_usd),
        None
    );
    assert_eq!(
        earnings
            .upcoming
            .as_ref()
            .and_then(|u| u.revenue_estimate_usd),
        Some(95_000_000_000.0)
    );

    // 4. Regime must NOT fire ValueTrap.
    let regime = classify_contrarian_regime(&EmpiricalFlagInputs {
        valuation: Some(&val),
        eps_revisions: Some(&eps_rev),
        ..EmpiricalFlagInputs::default()
    });
    assert!(
        !matches!(
            regime.regime,
            Some(ContrarianRegime::ValueTrap | ContrarianRegime::CrowdedValueTrap)
        ),
        "dual-class entity must not trigger ValueTrap: {regime:?}"
    );

    // 5. When vendor entity market cap is absent AND XBRL multi-class ambiguity exists,
    //    refuse cross-class price * XBRL_shares multiplication.
    let mut multi_class_row = xbrl_rows[0].clone();
    multi_class_row.basic_shares = None;
    multi_class_row.diluted_shares = None;
    multi_class_row.fact_provenance_json =
        Some(r#"{"basic_shares_multi_class":{"concept":"dei:EntityCommonStockSharesOutstanding[multi_class_ambiguous]"}}"#.to_string());
    let val_no_mcap = compute_valuation_stats_with_history(
        Some(&quote),
        None,
        &[multi_class_row],
        IssuerClass::BankOrInsurer,
        &[],
        &[],
    );
    assert_eq!(val_no_mcap.market_cap_usd, None);
    assert_eq!(val_no_mcap.status, MetricStatus::Thin);
    assert_eq!(
        val_no_mcap.confidence_flag.as_deref(),
        Some("share_class_or_adr_mismatch")
    );
}

#[test]
fn dual_class_near_parity_share_prices_preserve_entity_market_cap() {
    let quote = MarketQuoteRecord {
        symbol: "GOOGL".to_string(),
        source: "finnhub".to_string(),
        price: 180.0,
        change: None,
        change_pct: None,
        high: Some(182.0),
        low: Some(178.0),
        open: Some(179.0),
        prev_close: Some(179.5),
        quote_ts: Some(1_796_600_000),
        updated_at: 1_796_600_000,
    };

    // 52w range is Aligned across classes ($140..$210 vs $180 quote), while Finnhub reports
    // $2,200B consolidated entity market cap and 5.8B Class-A shares (~47.5% of equity).
    let metric_body = serde_json::json!({
        "metric": {
            "marketCapitalization": 2_200_000.0,
            "peTTM": 22.0,
            "pbAnnual": 6.29,
            "52WeekLow": 140.0,
            "52WeekHigh": 210.0
        }
    })
    .to_string();
    let mut val_cache = finnhub::parse_basic_financials_json(&metric_body, "GOOGL")
        .expect("parse")
        .expect("cache");
    val_cache.shares_outstanding = Some(5_800_000_000.0);

    // (a) Latest XBRL row flagged with multi-class ambiguity.
    let mut xbrl_flagged = Vec::new();
    for (end, fp, filed) in [
        ("2026-09-30", "Q3", "2026-10-28"),
        ("2026-06-30", "Q2", "2026-07-28"),
        ("2026-03-31", "Q1", "2026-04-28"),
        ("2025-12-31", "Q4", "2026-02-04"),
    ] {
        let mut r = blank_xbrl_row(end, fp, filed);
        r.net_income_usd = Some(25_000_000_000.0); // $100B TTM
        r.equity_usd = Some(350_000_000_000.0);
        if end == "2026-09-30" {
            r.fact_provenance_json = Some(
                r#"{"basic_shares_multi_class":{"concept":"dei:EntityCommonStockSharesOutstanding[multi_class_ambiguous]"}}"#
                    .to_string(),
            );
        }
        xbrl_flagged.push(r);
    }

    let val_a = compute_valuation_stats_with_history(
        Some(&quote),
        Some(&val_cache),
        &xbrl_flagged,
        IssuerClass::GeneralCorporate,
        &[],
        &[],
    );
    let mcap_a = val_a.market_cap_usd.expect("entity market cap kept");
    assert!(
        (mcap_a - 2_200_000_000_000.0).abs() < 1_000_000.0,
        "flagged multi-class issuer must not overwrite $2.2T entity cap with $1.044T single-class cap; got {mcap_a}"
    );
    assert!((val_a.pe_ttm.expect("P/E") - 22.0).abs() < 0.05);
    assert!((val_a.pb.expect("P/B") - 6.29).abs() < 0.05);
    assert_eq!(
        val_a.confidence_flag.as_deref(),
        Some("share_class_or_adr_mismatch")
    );

    // (b) XBRL has no share counts at all, falling back to single-class vendor_shares (5.8B).
    let mut xbrl_no_shares = xbrl_flagged;
    xbrl_no_shares[0].fact_provenance_json = None;
    let val_b = compute_valuation_stats_with_history(
        Some(&quote),
        Some(&val_cache),
        &xbrl_no_shares,
        IssuerClass::GeneralCorporate,
        &[],
        &[],
    );
    let mcap_b = val_b.market_cap_usd.expect("entity market cap kept");
    assert!(
        (mcap_b - 2_200_000_000_000.0).abs() < 1_000_000.0,
        "single-class vendor shares diverging >15% from $2.2T must not override entity cap; got {mcap_b}"
    );
    assert!((val_b.pe_ttm.expect("P/E") - 22.0).abs() < 0.05);
    assert!((val_b.pb.expect("P/B") - 6.29).abs() < 0.05);
    assert_eq!(
        val_b.confidence_flag.as_deref(),
        Some("share_class_or_adr_mismatch")
    );
}

#[test]
fn annual_10k_newer_than_10q_propagates_multi_class_ambiguity() {
    let quote = MarketQuoteRecord {
        symbol: "DUAL".to_string(),
        source: "finnhub".to_string(),
        price: 100.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(1_772_000_000),
        updated_at: 1_772_000_000,
    };
    let mut fy = blank_xbrl_row("2025-12-31", "FY", "2026-02-20");
    fy.net_income_usd = Some(10_000_000_000.0);
    fy.equity_usd = Some(80_000_000_000.0);
    fy.fact_provenance_json = Some(
        r#"{"basic_shares_multi_class":{"concept":"dei:EntityCommonStockSharesOutstanding[multi_class_ambiguous]"}}"#
            .to_string(),
    );
    let mut q3 = blank_xbrl_row("2025-09-30", "Q3", "2025-11-01");
    q3.basic_shares = Some(500_000_000.0);
    q3.diluted_shares = Some(500_000_000.0);
    q3.net_income_usd = Some(2_500_000_000.0);

    let val = compute_valuation_stats_with_history(
        Some(&quote),
        None,
        &[fy, q3],
        IssuerClass::GeneralCorporate,
        &[],
        &[],
    );
    assert_eq!(val.market_cap_usd, None);
    assert_eq!(val.status, MetricStatus::Thin);
    assert_eq!(
        val.confidence_flag.as_deref(),
        Some("share_class_or_adr_mismatch")
    );
}

#[test]
fn missing_52w_range_still_suppresses_sub_1x_forward_pe_under_share_class_mismatch() {
    let quote = MarketQuoteRecord {
        symbol: "BRK-B".to_string(),
        source: "finnhub".to_string(),
        price: 560.72,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(1_796_600_000),
        updated_at: 1_796_600_000,
    };
    let metric_body = serde_json::json!({
        "metric": {
            "marketCapitalization": 1_192_270.0,
            "peTTM": 15.55
        }
    })
    .to_string();
    let val_cache = finnhub::parse_basic_financials_json(&metric_body, "BRK-B")
        .expect("parse")
        .expect("cache");
    assert_eq!(val_cache.week_52_low, None);
    assert_eq!(val_cache.week_52_high, None);

    let mut xbrl_rows = Vec::new();
    for (end, fp, filed) in [
        ("2026-09-30", "Q3", "2026-11-02"),
        ("2026-06-30", "Q2", "2026-08-03"),
        ("2026-03-31", "Q1", "2026-05-04"),
        ("2025-12-31", "Q4", "2026-02-24"),
    ] {
        let mut r = blank_xbrl_row(end, fp, filed);
        r.basic_shares = Some(1_429_998.0);
        r.diluted_shares = Some(1_429_998.0);
        r.net_income_usd = Some(19_167_500_000.0);
        xbrl_rows.push(r);
    }

    let upcoming_eps: Vec<EarningsRecord> =
        ["2027-02-28", "2027-05-05", "2027-08-05", "2027-11-05"]
            .into_iter()
            .enumerate()
            .map(|(i, period)| EarningsRecord {
                symbol: "BRK-B".to_string(),
                period: period.to_string(),
                record_type: "upcoming".to_string(),
                quarter: Some(((i + 3) % 4 + 1) as i64),
                year: Some(if i == 0 { 2026 } else { 2027 }),
                actual_eps: None,
                estimate_eps: Some(2_106.68), // sums to $8,426.72 NTM EPS -> 0.067x forward P/E
                surprise: None,
                surprise_pct: None,
                revenue_estimate: None,
                revenue_actual: None,
                hour: None,
                updated_at: 1_796_600_000,
            })
            .collect();

    let val = compute_valuation_stats_with_history(
        Some(&quote),
        Some(&val_cache),
        &xbrl_rows,
        IssuerClass::BankOrInsurer,
        &upcoming_eps,
        &[],
    );
    assert_eq!(val.forward_pe, None);
    assert!(
        val.suppressed_multiples
            .iter()
            .any(|s| s.metric == "forward_pe"),
        "expected suppressed forward_pe entry, got {:?}",
        val.suppressed_multiples
    );
}

#[test]
fn pit_5y_percentiles_suppressed_when_historical_xbrl_row_is_multi_class_ambiguous() {
    let quote = MarketQuoteRecord {
        symbol: "HIST".to_string(),
        source: "finnhub".to_string(),
        price: 100.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(1_796_600_000),
        updated_at: 1_796_600_000,
    };
    let start = NaiveDate::from_ymd_opt(2021, 1, 15).expect("date");
    let mut daily_prices = Vec::new();
    for m in 0..70_i64 {
        let dt = start + Duration::days(m * 30);
        daily_prices.push(EquityDailyPriceRecord {
            symbol: "HIST".to_string(),
            trade_date: dt.format("%Y-%m-%d").to_string(),
            close_usd: 90.0 + (m as f64) * 0.2,
            adj_close_usd: None,
            split_factor: 1.0,
            source: "yahoo".to_string(),
            updated_at: 1_796_600_000,
        });
    }

    // Latest rows look clean (so `share_class_mismatch` is false), while an older historical row
    // carries `basic_shares_multi_class` ambiguity in provenance JSON.
    let mut xbrl_rows = Vec::new();
    for (idx, (end, fp, filed)) in [
        ("2026-09-30", "Q3", "2026-11-01"),
        ("2026-06-30", "Q2", "2026-08-01"),
        ("2026-03-31", "Q1", "2026-05-01"),
        ("2025-12-31", "FY", "2026-02-15"),
        ("2024-12-31", "FY", "2025-02-15"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut r = blank_xbrl_row(end, fp, filed);
        r.net_income_usd = Some(if fp == "FY" {
            4_000_000_000.0
        } else {
            1_000_000_000.0
        });
        r.equity_usd = Some(20_000_000_000.0);
        if idx < 4 {
            r.basic_shares = Some(1_000_000_000.0);
            r.diluted_shares = Some(1_000_000_000.0);
        } else {
            r.fact_provenance_json = Some(
                r#"{"basic_shares_multi_class":{"concept":"dei:EntityCommonStockSharesOutstanding[multi_class_ambiguous]"}}"#
                    .to_string(),
            );
        }
        xbrl_rows.push(r);
    }

    let val = compute_valuation_stats_with_history(
        Some(&quote),
        None,
        &xbrl_rows,
        IssuerClass::GeneralCorporate,
        &[],
        &daily_prices,
    );
    assert_eq!(val.valuation_history_basis, None);
    assert_eq!(val.pe_ttm_5y_pctl, None);
    assert_eq!(
        val.pit_history_null_reason, None,
        "multi-class suppression must not be mislabeled as InsufficientHistory"
    );
    assert_eq!(val.status, MetricStatus::Ok);

    // By contrast, genuinely short daily history (< 1260 calendar days) must emit InsufficientHistory.
    let short_val = compute_valuation_stats_with_history(
        Some(&quote),
        None,
        &xbrl_rows[..4],
        IssuerClass::GeneralCorporate,
        &[],
        &daily_prices[..15],
    );
    assert!(
        matches!(
            short_val.pit_history_null_reason,
            Some(MetricNullReason::InsufficientHistory { .. })
        ),
        "short PIT history (<1260d) must emit InsufficientHistory: {:?}",
        short_val.pit_history_null_reason
    );
}

#[test]
fn prop_cash_burn_monotonicity() {
    use crowd_vs_cash::stats::{RegimeThresholds, evaluate_forensic_gate};

    for &(rev, sbc, capex, mcap) in &[
        (
            1_000_000_000.0_f64,
            100_000_000.0_f64,
            20_000_000.0_f64,
            5_000_000_000.0_f64,
        ),
        (500_000_000.0, 40_000_000.0, 50_000_000.0, 2_000_000_000.0),
    ] {
        let mut prev_high_sbc_burn = false;
        let mut prev_gate_active = false;
        let mut val = compute_valuation_stats(None, None, &[]);
        val.market_cap_usd = Some(mcap);

        // Sweep OCF monotonically downward from +5*sbc through 0 to -5*sbc.
        for step in (-50..=50).rev() {
            let ocf = (step as f64) * 0.1 * sbc;
            let mut q = blank_xbrl_row("2026-09-30", "FY", "2026-11-01");
            q.revenue_usd = Some(rev);
            q.sbc_usd = Some(sbc);
            q.capex_usd = Some(capex);
            q.ocf_usd = Some(ocf);
            let forensics = compute_forensics(ForensicsInput {
                rows: &[q],
                issuer: IssuerClass::GeneralCorporate,
                ..Default::default()
            });
            let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
                valuation: Some(&val),
                forensics: Some(&forensics),
                ..Default::default()
            });
            let gate = evaluate_forensic_gate(
                &EmpiricalFlagInputs {
                    valuation: Some(&val),
                    forensics: Some(&forensics),
                    ..Default::default()
                },
                &RegimeThresholds::DEFAULT,
            );
            let high_sbc = flags.iter().any(|f| f == "high_sbc_burn");
            if prev_high_sbc_burn {
                assert!(
                    high_sbc,
                    "high_sbc_burn flipped true->false as ocf decreased to {ocf} (sbc={sbc}, rev={rev})"
                );
            }
            if prev_gate_active {
                assert!(
                    gate.active,
                    "value_trap_gate_active flipped true->false as ocf decreased to {ocf} (sbc={sbc}, fcf={})",
                    ocf - capex
                );
            }
            prev_high_sbc_burn = high_sbc;
            prev_gate_active = gate.active;
        }
        // Sanity: deep negative OCF must remain active.
        assert!(
            prev_high_sbc_burn,
            "deep negative OCF must keep high_sbc_burn active"
        );
        assert!(
            prev_gate_active,
            "deep negative OCF must keep forensic gate active"
        );
    }
}

#[test]
fn test_8k_item_203_small_principal_never_escalates() {
    use crowd_vs_cash::stats::{
        EvComponents, RegimeThresholds, assess_debt_obligation_materiality,
    };

    let mut val = compute_valuation_stats(None, None, &[]);
    val.market_cap_usd = Some(6_500_000_000.0);
    val.enterprise_value_usd = Some(10_000_000_000.0);
    val.ev_components = Some(EvComponents {
        market_cap_usd: Some(6_500_000_000.0),
        total_debt_usd: Some(3_500_000_000.0), // gross_debt / EV = 0.35 >= 0.15
        cash_st_inv_usd: Some(0.0),
        preferred_stock_usd: None,
        minority_interest_usd: None,
        operating_lease_liability_usd: None,
    });
    let small_principal = 0.005 * 6_500_000_000.0; // 0.5% of market cap
    let mat = assess_debt_obligation_materiality(
        &EmpiricalFlagInputs {
            valuation: Some(&val),
            total_assets_usd: Some(8_000_000_000.0),
            ..Default::default()
        },
        Some(small_principal),
        &RegimeThresholds::DEFAULT,
    );
    assert!(
        !mat.is_material(),
        "small parsed Item 2.03 principal (0.5% of mcap) must never escalate despite gross_debt/EV=0.35: {mat:?}"
    );
}

#[test]
fn test_q4_diluted_eps_antidilution_flip() {
    use crowd_vs_cash::stats::compute_sec_fundamentals_stats;

    let body_with_q4_shares = serde_json::json!({
        "facts": {
            "us-gaap": {
                "NetIncomeLoss": {
                    "units": {
                        "USD": [
                            {"start": "2025-01-01", "end": "2025-09-30", "val": -30_000_000.0, "accn": "0001", "fp": "Q3", "form": "10-Q", "filed": "2025-11-01"},
                            {"start": "2025-01-01", "end": "2025-12-31", "val": 60_000_000.0, "accn": "0002", "fp": "FY", "form": "10-K", "filed": "2026-02-15"}
                        ]
                    }
                },
                "EarningsPerShareDiluted": {
                    "units": {
                        "USD/shares": [
                            {"start": "2025-01-01", "end": "2025-09-30", "val": -0.30, "accn": "0001", "fp": "Q3", "form": "10-Q", "filed": "2025-11-01"},
                            {"start": "2025-01-01", "end": "2025-12-31", "val": 0.50, "accn": "0002", "fp": "FY", "form": "10-K", "filed": "2026-02-15"}
                        ]
                    }
                },
                "WeightedAverageNumberOfDilutedSharesOutstanding": {
                    "units": {
                        "shares": [
                            {"start": "2025-01-01", "end": "2025-09-30", "val": 100_000_000.0, "accn": "0001", "fp": "Q3", "form": "10-Q", "filed": "2025-11-01"},
                            {"start": "2025-10-01", "end": "2025-12-31", "val": 120_000_000.0, "accn": "0002", "fp": "FY", "form": "10-K", "filed": "2026-02-15"},
                            {"start": "2025-01-01", "end": "2025-12-31", "val": 120_000_000.0, "accn": "0002", "fp": "FY", "form": "10-K", "filed": "2026-02-15"}
                        ]
                    }
                }
            }
        }
    })
    .to_string();

    let rows = parse_xbrl_company_facts_json(&body_with_q4_shares, "EPSQ").expect("parse xbrl");
    let q4 = rows
        .iter()
        .find(|r| r.period_end == "2025-12-31" && r.fiscal_period == "Q4")
        .expect("standalone Q4 row derived from NI");
    assert_eq!(
        q4.net_income_usd,
        Some(90_000_000.0),
        "standalone Q4 net income must be 60M - (-30M) = 90M"
    );
    let q4_eps = q4
        .eps_diluted
        .expect("Q4 diluted EPS must be derived from Q4 NI / standalone Q4 diluted shares");
    assert!(
        (q4_eps - 0.75).abs() < 1e-6,
        "Q4 diluted EPS must be +$0.75 (90M / 120M), never +$0.80: got {q4_eps}"
    );

    // Without standalone Q4 diluted shares, Q4 EPS must remain None (never FY - 9M YTD = +$0.80).
    let body_without_q4_shares = serde_json::json!({
        "facts": {
            "us-gaap": {
                "NetIncomeLoss": {
                    "units": {
                        "USD": [
                            {"start": "2025-01-01", "end": "2025-09-30", "val": -30_000_000.0, "accn": "0001", "fp": "Q3", "form": "10-Q", "filed": "2025-11-01"},
                            {"start": "2025-01-01", "end": "2025-12-31", "val": 60_000_000.0, "accn": "0002", "fp": "FY", "form": "10-K", "filed": "2026-02-15"}
                        ]
                    }
                },
                "EarningsPerShareDiluted": {
                    "units": {
                        "USD/shares": [
                            {"start": "2025-01-01", "end": "2025-09-30", "val": -0.30, "accn": "0001", "fp": "Q3", "form": "10-Q", "filed": "2025-11-01"},
                            {"start": "2025-01-01", "end": "2025-12-31", "val": 0.50, "accn": "0002", "fp": "FY", "form": "10-K", "filed": "2026-02-15"}
                        ]
                    }
                },
                "WeightedAverageNumberOfDilutedSharesOutstanding": {
                    "units": {
                        "shares": [
                            {"start": "2025-01-01", "end": "2025-09-30", "val": 100_000_000.0, "accn": "0001", "fp": "Q3", "form": "10-Q", "filed": "2025-11-01"},
                            {"start": "2025-01-01", "end": "2025-12-31", "val": 120_000_000.0, "accn": "0002", "fp": "FY", "form": "10-K", "filed": "2026-02-15"}
                        ]
                    }
                }
            }
        }
    })
    .to_string();
    let rows_no_sh =
        parse_xbrl_company_facts_json(&body_without_q4_shares, "EPSQ").expect("parse xbrl");
    let q4_no_sh = rows_no_sh
        .iter()
        .find(|r| r.period_end == "2025-12-31" && r.fiscal_period == "Q4")
        .expect("standalone Q4 row");
    assert_eq!(
        q4_no_sh.eps_diluted, None,
        "Q4 EPS must be None without standalone Q4 diluted shares"
    );
    let sec_stats = compute_sec_fundamentals_stats(&rows_no_sh);
    assert_eq!(
        sec_stats.latest_quarterly_eps_diluted_usd, None,
        "SEC fundamentals must not synthesize Q4 EPS without standalone Q4 shares"
    );
    assert!(
        matches!(
            sec_stats.eps_diluted_null_reason,
            Some(crowd_vs_cash::stats::MetricNullReason::MissingXbrl { .. })
        ),
        "SEC fundamentals must emit MissingXbrl when standalone Q4 diluted shares are absent: {:?}",
        sec_stats.eps_diluted_null_reason
    );
}

#[test]
fn prop_yield_space_continuity() {
    // 1. Direct yield percentile continuity across zero-crossings and >200x P/E.
    let mcap = 1_000_000_000.0_f64;
    let hist_ni = [
        -80_000_000.0,
        -20_000_000.0,
        0.0,
        1_000_000.0, // 1000x P/E
        4_000_000.0, // 250x P/E
        25_000_000.0,
        50_000_000.0,
        100_000_000.0,
        150_000_000.0,
    ];
    let hist_yields: Vec<f64> = hist_ni.iter().map(|ni| ni / mcap).collect();
    let mut prev_pctl: Option<f64> = None;
    for step in -10..=20 {
        let cur_ni = (step as f64) * 0.01 * mcap;
        let cur_y = cur_ni / mcap;
        let pctl = valuation_yield_percentile(&hist_yields, cur_y)
            .expect("yield percentile must never drop across zero or >200x P/E");
        if let Some(pp) = prev_pctl {
            assert!(
                pctl <= pp + 1e-9,
                "richness percentile must be monotonically non-increasing as earnings increase: {cur_y} -> {pctl} > {pp}"
            );
        }
        prev_pctl = Some(pctl);
    }

    // 2. Finnhub fallback series must not blackout when >25% of historical P/E values are negative or >200x.
    let mut series_pe = Vec::new();
    for i in 0..20 {
        let mult = match i % 5 {
            0 => -12.0,
            1 => 350.0, // >200x P/E
            2 => -0.3,  // small negative P/E (-0.5 <= v < 0)
            3 => 25.0,
            _ => 40.0,
        };
        series_pe.push(
            serde_json::json!({ "period": format!("202{}-0{}-01", i / 4 + 1, (i % 4) + 1), "v": mult }),
        );
    }
    let metric_body = serde_json::json!({
        "metric": {
            "marketCapitalization": 1_000.0,
            "peTTM": 30.0
        },
        "series": {
            "quarterly": {
                "pe": series_pe
            }
        }
    })
    .to_string();
    let val_cache = finnhub::parse_basic_financials_json(&metric_body, "YLD")
        .expect("parse")
        .expect("cache");
    let val = compute_valuation_stats(None, Some(&val_cache), &[]);
    assert!(
        val.pe_ttm_5y_pctl.is_some(),
        "Finnhub series with >200x and negative multiples must not trigger 25% discard blackout: {val:?}"
    );
}

#[test]
fn test_news_velocity_spike_reachable_on_short_baseline_n_8_to_18() {
    use crowd_vs_cash::db::repo::TextEvidenceRecord;
    use crowd_vs_cash::stats::compute_news_velocity_stats;

    let now_ts = 1_796_600_000_i64;
    // 29.5 days (30 calendar days observed) -> N = 8 baseline 72h windows (30d <= sample_days < 57d).
    // Include one historical 6-cluster window among 7 quiet windows so a tie with the max
    // produces mid-rank = (7 + 0.5) / 8 * 100 = 93.75% (< 95% ceiling, >= 90%).
    let mut rows = Vec::new();
    // Anchor at -29d 12h so sample_days == 30 and full_72h_blocks == 9 -> baseline_windows == 8.
    rows.push(TextEvidenceRecord {
        id: "anchor".into(),
        symbol: "NVSP".into(),
        source: "finnhub".into(),
        title_or_text: "[Reuters] NVSP annual meeting notice".into(),
        url: Some("https://example.com/anchor".into()),
        published_at: now_ts - 29 * 86_400 - 43_200,
    });
    let hist_topics = [
        "NVSP expands manufacturing facility in Austin Texas",
        "NVSP appoints chief financial officer from healthcare sector",
        "NVSP launches cloud telemetry software suite for utilities",
        "NVSP signs multi year power purchase agreement in Nevada",
        "NVSP closes senior unsecured credit facility amendment",
        "NVSP hosts annual investor technology day in New York",
    ];
    for b in 1..=8_i64 {
        let ts = now_ts - b * 3 * 86_400 - 3600;
        let count = if b == 4 { 6 } else { 1 };
        for (j, topic) in hist_topics.iter().enumerate().take(count) {
            let title = if b == 4 {
                format!("[Reuters] {topic}")
            } else {
                format!("[Reuters] NVSP routine quarterly update item {b}")
            };
            rows.push(TextEvidenceRecord {
                id: format!("{b}_{j}"),
                symbol: "NVSP".into(),
                source: "finnhub".into(),
                title_or_text: title,
                url: Some(format!("https://example.com/{b}/{j}")),
                published_at: ts - (j as i64) * 600,
            });
        }
    }
    // Current 3d window: 6 distinct clusters across 3 distinct publishers (all hard catalysts).
    let distinct_topics = [
        "NVSP raises full year revenue guidance after Q4 beat",
        "NVSP announces $500M accelerated share repurchase program",
        "NVSP wins FDA clearance for next generation diagnostic",
        "NVSP settles patent litigation with major competitor",
        "NVSP upgraded to outperform by Morgan Stanley analysts",
        "NVSP acquires European industrial automation supplier",
    ];
    for (k, topic) in distinct_topics.iter().enumerate() {
        let pub_name = ["Reuters", "Bloomberg", "WSJ"][k % 3];
        rows.push(TextEvidenceRecord {
            id: (100 + k).to_string(),
            symbol: "NVSP".into(),
            source: "finnhub".into(),
            title_or_text: format!("[{pub_name}] {topic}"),
            url: Some(format!("https://example.com/recent/{k}")),
            published_at: now_ts - ((k as i64) + 1) * 3600,
        });
    }
    let stats =
        compute_news_velocity_stats(&rows, "finnhub", "NVSP", "NVSP Corp", &[], now_ts, None);
    assert_eq!(
        stats.status,
        MetricStatus::Ok,
        "short baseline >=30d must be Ok: {stats:?}"
    );
    let flags = evaluate_empirical_flags(&EmpiricalFlagInputs {
        news_velocity: Some(&stats),
        ..Default::default()
    });
    assert!(
        flags.contains(&"news_volume_spike".to_string()),
        "N=9 baseline with clear Poisson spike must fire news_volume_spike (pctl={:?}): {flags:?}",
        stats.percentile_90d
    );
}

#[test]
fn test_share_class_dual_class_vs_adr_vs_price_skew() {
    // (a) +20% intraday move vs stale vendor mcap -> Aligned, live market cap used.
    let quote_move = MarketQuoteRecord {
        symbol: "MOVE".into(),
        source: "finnhub".into(),
        price: 120.0,
        change: Some(20.0),
        change_pct: Some(20.0),
        high: None,
        low: None,
        open: None,
        prev_close: Some(100.0),
        quote_ts: Some(1_796_600_000),
        updated_at: 1_796_600_000,
    };
    let metric_move = serde_json::json!({
        "metric": {
            "marketCapitalization": 100_000.0, // $100B at yesterday's $100 close
            "peTTM": 20.0,
            "52WeekLow": 80.0,
            "52WeekHigh": 125.0
        }
    })
    .to_string();
    let val_cache_move = finnhub::parse_basic_financials_json(&metric_move, "MOVE")
        .expect("parse")
        .expect("cache");
    let mut xbrl_move = blank_xbrl_row("2026-09-30", "FY", "2026-11-01");
    xbrl_move.basic_shares = Some(1_000_000_000.0);
    xbrl_move.diluted_shares = Some(1_000_000_000.0);
    xbrl_move.net_income_usd = Some(5_000_000_000.0);
    let val_move = compute_valuation_stats_with_history(
        Some(&quote_move),
        Some(&val_cache_move),
        &[xbrl_move],
        IssuerClass::GeneralCorporate,
        &[],
        &[],
    );
    assert_ne!(
        val_move.confidence_flag.as_deref(),
        Some("share_class_or_adr_mismatch"),
        "+20% intraday move must not trigger share_class_or_adr_mismatch: {val_move:?}"
    );
    let mcap_move = val_move.market_cap_usd.expect("live market cap");
    assert!(
        (mcap_move - 120_000_000_000.0).abs() < 1_000_000.0,
        "live market cap must reflect $120 * 1B = $120B, got {mcap_move}"
    );

    // (b) Two-class US common (cover-page basic_shares = 5.8B, consolidated diluted_shares = 12.22B, vendor mcap = $2.2T at $180).
    let quote_dual = MarketQuoteRecord {
        symbol: "GOOGL".into(),
        source: "finnhub".into(),
        price: 180.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: Some(180.0),
        quote_ts: Some(1_796_600_000),
        updated_at: 1_796_600_000,
    };
    let metric_dual = serde_json::json!({
        "metric": {
            "marketCapitalization": 2_200_000.0,
            "peTTM": 22.0,
            "52WeekLow": 140.0,
            "52WeekHigh": 210.0
        }
    })
    .to_string();
    let val_cache_dual = finnhub::parse_basic_financials_json(&metric_dual, "GOOGL")
        .expect("parse")
        .expect("cache");
    let mut xbrl_dual = blank_xbrl_row("2026-09-30", "FY", "2026-11-01");
    xbrl_dual.basic_shares = Some(5_800_000_000.0); // single-class Class A cover shares
    xbrl_dual.diluted_shares = Some(12_220_000_000.0); // consolidated GAAP diluted shares
    xbrl_dual.net_income_usd = Some(100_000_000_000.0);
    let val_dual = compute_valuation_stats_with_history(
        Some(&quote_dual),
        Some(&val_cache_dual),
        &[xbrl_dual],
        IssuerClass::GeneralCorporate,
        &[],
        &[],
    );
    assert_ne!(
        val_dual.confidence_flag.as_deref(),
        Some("share_class_or_adr_mismatch"),
        "two-class US common with aligned consolidated diluted_shares must stay Aligned: {val_dual:?}"
    );

    // (c) 1:5 ADR mismatch (quote=$180, 52w=$130..$210, vendor mcap=$930B -> 5.17B ADRs vs 25.9B ordinary shares).
    let quote_adr = MarketQuoteRecord {
        symbol: "TSM".into(),
        source: "finnhub".into(),
        price: 180.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: Some(180.0),
        quote_ts: Some(1_796_600_000),
        updated_at: 1_796_600_000,
    };
    let metric_adr = serde_json::json!({
        "metric": {
            "marketCapitalization": 930_000.0,
            "peTTM": 23.25,
            "52WeekLow": 130.0,
            "52WeekHigh": 210.0
        }
    })
    .to_string();
    let val_cache_adr = finnhub::parse_basic_financials_json(&metric_adr, "TSM")
        .expect("parse")
        .expect("cache");
    let mut xbrl_adr = blank_xbrl_row("2026-09-30", "FY", "2026-11-01");
    xbrl_adr.basic_shares = Some(25_930_000_000.0);
    xbrl_adr.diluted_shares = Some(25_930_000_000.0);
    xbrl_adr.net_income_usd = Some(40_000_000_000.0);
    let adr_rows = [xbrl_adr];
    let val_adr = compute_valuation_stats_with_history(
        Some(&quote_adr),
        Some(&val_cache_adr),
        &adr_rows,
        IssuerClass::GeneralCorporate,
        &[],
        &[],
    );
    assert_eq!(
        val_adr.confidence_flag.as_deref(),
        Some("share_class_or_adr_mismatch"),
        "1:5 ADR mismatch must flag share_class_or_adr_mismatch even when 52w range is in ADR units"
    );

    // Verify ADR EconomicShareRatioMismatch does NOT quarantine vendor per-ADR EPS revisions/earnings,
    // while ShareClassAlignment::Mismatched (>3x 52w range divergence) still quarantines both.
    let adr_align =
        detect_share_class_alignment(Some(&quote_adr), Some(&val_cache_adr), &adr_rows, &[]);
    assert!(matches!(
        adr_align,
        ShareClassAlignment::EconomicShareRatioMismatch { .. }
    ));
    let eps_snaps = vec![
        EpsEstimateSnapshotRecord {
            symbol: "TSM".into(),
            target_period: "2026Q4".into(),
            captured_date: "2026-09-15".into(),
            eps_estimate: 2.0,
            revenue_est: None,
        },
        EpsEstimateSnapshotRecord {
            symbol: "TSM".into(),
            target_period: "2026Q4".into(),
            captured_date: "2026-10-15".into(),
            eps_estimate: 2.2,
            revenue_est: None,
        },
    ];
    let adr_rev = compute_eps_revision_stats_with_alignment(
        &eps_snaps,
        Some("2026Q4"),
        adr_align,
        Some(quote_adr.price),
    );
    assert_eq!(adr_rev.status, MetricStatus::Ok);
    assert_eq!(adr_rev.eps_current_usd, Some(2.2));
    let earn_rows = vec![EarningsRecord {
        symbol: "TSM".into(),
        record_type: "upcoming".into(),
        period: "2026-12-31".into(),
        quarter: Some(4),
        year: Some(2026),
        actual_eps: None,
        estimate_eps: Some(2.2),
        surprise: None,
        surprise_pct: None,
        revenue_estimate: None,
        revenue_actual: None,
        hour: None,
        updated_at: 1,
    }];
    let adr_earn = compute_earnings_stats_with_alignment(&earn_rows, Some("2026-10-15"), adr_align);
    assert_eq!(adr_earn.status, MetricStatus::Ok);
    assert_eq!(
        adr_earn.upcoming.as_ref().and_then(|u| u.eps_estimate_usd),
        Some(2.2)
    );

    let per_share_mismatch = ShareClassAlignment::Mismatched {
        quote_price_usd: 450.0,
        vendor_52w_low_usd: Some(400_000.0),
        vendor_52w_high_usd: Some(700_000.0),
    };
    let quarantined_rev = compute_eps_revision_stats_with_alignment(
        &eps_snaps,
        Some("2026Q4"),
        per_share_mismatch,
        Some(450.0),
    );
    assert_eq!(quarantined_rev.status, MetricStatus::Thin);
    assert_eq!(quarantined_rev.eps_current_usd, None);
    let quarantined_earn =
        compute_earnings_stats_with_alignment(&earn_rows, Some("2026-10-15"), per_share_mismatch);
    assert_eq!(quarantined_earn.status, MetricStatus::Thin);
    assert_eq!(
        quarantined_earn
            .upcoming
            .as_ref()
            .and_then(|u| u.eps_estimate_usd),
        None
    );
}

#[test]
fn prop_stock_split_invariance() {
    let start = NaiveDate::from_ymd_opt(2020, 1, 15).expect("date");
    let split_dt = NaiveDate::from_ymd_opt(2024, 6, 10).expect("split date");

    // Build 6 annual FY rows + 24 quarterly rows (2020-2025) with 1% annual organic dilution.
    let mut base_xbrl = Vec::new();
    let mut prev_sh = 100_000_000.0_f64;
    for yr in 2020..=2025_i32 {
        let fy_sh = prev_sh * 1.01;
        prev_sh = fy_sh;
        let fy_end = format!("{yr}-12-31");
        let fy_filed = format!("{}-02-15", yr + 1);
        let mut fy = blank_xbrl_row(&fy_end, "FY", &fy_filed);
        fy.first_filed_date = Some(fy_filed);
        fy.net_income_usd = Some(4_000_000_000.0);
        fy.equity_usd = Some(20_000_000_000.0);
        fy.basic_shares = Some(fy_sh);
        fy.diluted_shares = Some(fy_sh);
        base_xbrl.push(fy);

        for (q_idx, (mmdd, fp, f_mmdd, f_next_yr)) in [
            ("03-31", "Q1", "05-01", false),
            ("06-30", "Q2", "08-01", false),
            ("09-30", "Q3", "11-01", false),
            ("12-31", "Q4", "02-15", true),
        ]
        .into_iter()
        .enumerate()
        {
            let q_end = format!("{yr}-{mmdd}");
            let q_filed = format!("{}-{f_mmdd}", if f_next_yr { yr + 1 } else { yr });
            let q_sh = fy_sh * (0.997 + 0.001 * (q_idx as f64));
            let mut q = blank_xbrl_row(&q_end, fp, &q_filed);
            q.first_filed_date = Some(q_filed);
            q.net_income_usd = Some(1_000_000_000.0);
            q.equity_usd = Some(20_000_000_000.0);
            q.basic_shares = Some(q_sh);
            q.diluted_shares = Some(q_sh);
            base_xbrl.push(q);
        }
    }

    let mut base_prices = Vec::new();
    let mut dt = start;
    let end_dt = NaiveDate::from_ymd_opt(2026, 3, 1).expect("end date");
    while dt <= end_dt {
        let days = (dt - start).num_days() as f64;
        base_prices.push(EquityDailyPriceRecord {
            symbol: "SPLT".into(),
            trade_date: dt.format("%Y-%m-%d").to_string(),
            close_usd: 500.0 + 0.2 * days,
            adj_close_usd: None,
            split_factor: 1.0,
            source: "yahoo".into(),
            updated_at: 1_796_600_000,
        });
        dt += Duration::days(3);
    }

    let base_quote = MarketQuoteRecord {
        symbol: "SPLT".into(),
        source: "finnhub".into(),
        price: 950.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(1_796_600_000),
        updated_at: 1_796_600_000,
    };

    let base_val = compute_valuation_stats_with_history(
        Some(&base_quote),
        None,
        &base_xbrl,
        IssuerClass::GeneralCorporate,
        &[],
        &base_prices,
    );
    let base_for = compute_forensics(ForensicsInput {
        rows: &base_xbrl,
        issuer: IssuerClass::GeneralCorporate,
        daily_prices: &base_prices,
        ..Default::default()
    });
    let base_yoy = base_val
        .net_diluted_share_chg_yoy_pct
        .expect("base YoY share chg");
    let base_cagr = base_for
        .dilution
        .as_value()
        .and_then(|d| d.diluted_share_cagr_5y_pct)
        .expect("base 5y dilution CAGR");

    for &k in &[2.0_f64, 4.0, 10.0, 20.0, 50.0] {
        let mut split_prices = base_prices.clone();
        for p in &mut split_prices {
            let pd = NaiveDate::parse_from_str(&p.trade_date, "%Y-%m-%d").expect("date");
            p.close_usd /= k;
            if pd < split_dt {
                p.split_factor = k;
            }
        }
        let mut split_xbrl = base_xbrl.clone();
        for r in &mut split_xbrl {
            let fd = NaiveDate::parse_from_str(
                r.first_filed_date.as_deref().expect("filed"),
                "%Y-%m-%d",
            )
            .expect("date");
            if fd >= split_dt {
                r.basic_shares = r.basic_shares.map(|s| s * k);
                r.diluted_shares = r.diluted_shares.map(|s| s * k);
            }
        }
        let mut split_quote = base_quote.clone();
        split_quote.price /= k;

        let split_val = compute_valuation_stats_with_history(
            Some(&split_quote),
            None,
            &split_xbrl,
            IssuerClass::GeneralCorporate,
            &[],
            &split_prices,
        );
        let split_for = compute_forensics(ForensicsInput {
            rows: &split_xbrl,
            issuer: IssuerClass::GeneralCorporate,
            daily_prices: &split_prices,
            ..Default::default()
        });
        assert!(
            (split_val.pe_ttm_5y_pctl.expect("split pe pctl")
                - base_val.pe_ttm_5y_pctl.expect("base pe pctl"))
            .abs()
                < 1e-4,
            "pe_ttm_5y_pctl must be invariant under {k}:1 split"
        );
        assert!(
            (split_val.pb_5y_pctl.expect("split pb pctl")
                - base_val.pb_5y_pctl.expect("base pb pctl"))
            .abs()
                < 1e-4,
            "pb_5y_pctl must be invariant under {k}:1 split"
        );
        let split_yoy = split_val
            .net_diluted_share_chg_yoy_pct
            .expect("split YoY share chg must be computed across split");
        assert!(
            (split_yoy - base_yoy).abs() < 1e-4,
            "net_diluted_share_chg_yoy_pct must be invariant under {k}:1 split: {split_yoy} vs {base_yoy}"
        );
        let split_cagr = split_for
            .dilution
            .as_value()
            .and_then(|d| d.diluted_share_cagr_5y_pct)
            .expect("split 5y dilution CAGR must be computed across split");
        assert!(
            (split_cagr - base_cagr).abs() < 1e-4,
            "5y dilution CAGR must be invariant under {k}:1 split: {split_cagr} vs {base_cagr}"
        );
    }

    // Post-filing 10:1 split with post-split Finnhub val_cache + quote vs pre-split latest XBRL filing:
    // split-adjusting XBRL shares before checking alignment must keep alignment Aligned.
    let k = 10.0_f64;
    let mut post_split_prices = base_prices.clone();
    for p in &mut post_split_prices {
        p.close_usd /= k;
        p.split_factor = k;
    }
    let post_split_quote = MarketQuoteRecord {
        symbol: "SPLT".into(),
        source: "finnhub".into(),
        price: 95.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: Some(95.0),
        quote_ts: Some(1_796_600_000),
        updated_at: 1_796_600_000,
    };
    // Latest FY2025 diluted shares = 100M * 1.01^6 ~ 106.15M pre-split -> 1.0615B post-split * $95 = ~$100.84B
    let latest_pre_sh = base_xbrl
        .iter()
        .find(|r| r.period_end == "2025-12-31" && r.fiscal_period == "FY")
        .and_then(|r| r.diluted_shares)
        .expect("latest fy shares");
    let post_split_mcap_m = (latest_pre_sh * k * 95.0) / 1e6;
    let val_cache_body = serde_json::json!({
        "metric": {
            "marketCapitalization": post_split_mcap_m,
            "peTTM": 25.0,
            "52WeekLow": 50.0,
            "52WeekHigh": 110.0
        }
    })
    .to_string();
    let post_split_val_cache = finnhub::parse_basic_financials_json(&val_cache_body, "SPLT")
        .expect("parse")
        .expect("cache");
    let post_split_align = detect_share_class_alignment(
        Some(&post_split_quote),
        Some(&post_split_val_cache),
        &base_xbrl,
        &post_split_prices,
    );
    assert_eq!(
        post_split_align,
        ShareClassAlignment::Aligned,
        "post-filing 10:1 split with split_factor=10 must stay Aligned: {post_split_align:?}"
    );
    let post_split_val = compute_valuation_stats_with_history(
        Some(&post_split_quote),
        Some(&post_split_val_cache),
        &base_xbrl,
        IssuerClass::GeneralCorporate,
        &[],
        &post_split_prices,
    );
    assert_ne!(
        post_split_val.confidence_flag.as_deref(),
        Some("share_class_or_adr_mismatch"),
        "post-filing 10:1 split must not set share_class_or_adr_mismatch: {post_split_val:?}"
    );

    // 3-FY-row split invariance for compute_dilution: both unsplit and 4:1 split must remain Computed.
    let fy_3_unsplit: Vec<SecXbrlQuarterRecord> = base_xbrl
        .iter()
        .filter(|r| r.fiscal_period == "FY")
        .take(3)
        .cloned()
        .collect();
    let mut fy_3_split = fy_3_unsplit.clone();
    fy_3_split[2].basic_shares = fy_3_split[2].basic_shares.map(|s| s * 4.0);
    fy_3_split[2].diluted_shares = fy_3_split[2].diluted_shares.map(|s| s * 4.0);
    let mut prices_4x = base_prices.clone();
    let split_3_dt = NaiveDate::from_ymd_opt(2022, 6, 1).expect("date");
    for p in &mut prices_4x {
        let pd = NaiveDate::parse_from_str(&p.trade_date, "%Y-%m-%d").expect("date");
        p.close_usd /= 4.0;
        if pd < split_3_dt {
            p.split_factor = 4.0;
        }
    }
    let dil_3_unsplit = compute_forensics(ForensicsInput {
        rows: &fy_3_unsplit,
        issuer: IssuerClass::GeneralCorporate,
        daily_prices: &base_prices,
        ..Default::default()
    });
    let dil_3_split = compute_forensics(ForensicsInput {
        rows: &fy_3_split,
        issuer: IssuerClass::GeneralCorporate,
        daily_prices: &prices_4x,
        ..Default::default()
    });
    assert!(
        dil_3_unsplit.dilution.as_value().is_some(),
        "3-FY-row unsplit dilution must be Computed: {:?}",
        dil_3_unsplit.dilution
    );
    assert!(
        dil_3_split.dilution.as_value().is_some(),
        "3-FY-row 4:1 split-adjusted dilution must be Computed (not split_consistent_shares Unavailable): {:?}",
        dil_3_split.dilution
    );
}

#[test]
fn buyback_efficiency_requires_explicit_repurchased_shares_and_excludes_cp_from_refi_cliff() {
    use crowd_vs_cash::stats::{CapitalInput, compute_capital, compute_refinancing_cliff};

    // 1. BuybackEfficiency: when repurchased_shares is absent, must emit MissingXbrl instead of
    //    inferring retired shares from diluted share delta.
    let quote = MarketQuoteRecord {
        symbol: "BUYB".into(),
        source: "finnhub".into(),
        price: 100.0,
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: None,
        updated_at: 1,
    };
    let mut prev_fy = blank_xbrl_row("2024-12-31", "FY", "2025-02-15");
    prev_fy.diluted_shares = Some(1_200_000.0);
    let mut curr_fy = blank_xbrl_row("2025-12-31", "FY", "2026-02-15");
    curr_fy.diluted_shares = Some(1_000_000.0);
    curr_fy.buybacks_usd = Some(20_000_000.0);
    let cap = compute_capital(CapitalInput {
        quote: Some(&quote),
        rows: &[prev_fy, curr_fy],
        issuer: IssuerClass::GeneralCorporate,
        ..Default::default()
    });
    assert!(
        matches!(
            cap.buyback_efficiency,
            crowd_vs_cash::stats::MetricValue::Unavailable { .. }
        ),
        "BuybackEfficiency must return MissingXbrl when explicit repurchased_shares fact is absent: {:?}",
        cap.buyback_efficiency
    );

    // 2. RefinancingCliff: short_term_debt backed solely by us-gaap:CommercialPaper must not be
    //    treated as a fixed-rate maturity cliff.
    let mut cp_fy = blank_xbrl_row("2025-12-31", "FY", "2026-02-15");
    cp_fy.operating_income_usd = Some(100_000_000.0);
    cp_fy.interest_expense_usd = Some(50_000_000.0); // 2.0x coverage (would drop <1.75x if repriced)
    cp_fy.total_debt_usd = Some(2_000_000_000.0);
    cp_fy.short_term_debt_usd = Some(1_500_000_000.0);
    cp_fy.cash_st_inv_usd = Some(100_000_000.0);
    cp_fy.ocf_usd = Some(120_000_000.0);
    cp_fy.capex_usd = Some(20_000_000.0);
    cp_fy.fact_provenance_json = Some(
        r#"{"short_term_debt":{"concept":"us-gaap:CommercialPaper","accession_no":"0001","form":"10-K","filed":"2026-02-15"}}"#
            .to_string(),
    );
    let cliff = compute_refinancing_cliff(ForensicsInput {
        rows: &[cp_fy],
        issuer: IssuerClass::GeneralCorporate,
        benchmark_5y_treasury_pct: Some(4.5),
        hy_oas_pct: Some(5.0),
        ig_oas_pct: Some(1.5),
        ..Default::default()
    });
    let v = cliff.as_value().expect("computed refinancing cliff");
    assert!(
        !v.refinancing_cliff,
        "floating-rate CommercialPaper must be excluded from near-term fixed rollover cliff: {v:?}"
    );
}

#[test]
fn prop_guard_percentile_feasibility() {
    use crowd_vs_cash::stats::{
        PERCENTILE_GUARD_PAIRS, is_percentile_guard_feasible, min_achievable_mid_rank_percentile,
    };

    for &(name, min_guard, threshold, is_upper_tail) in PERCENTILE_GUARD_PAIRS {
        if is_upper_tail {
            assert!(
                is_percentile_guard_feasible(min_guard, threshold),
                "upper-tail guard '{name}' (N={min_guard}, pctl>={threshold}) must be strictly reachable under mid-rank"
            );
        } else {
            let min_p = min_achievable_mid_rank_percentile(min_guard)
                .expect("min sample guard must be > 0");
            assert!(
                min_p < threshold,
                "lower-tail guard '{name}' (N={min_guard}, pctl<={threshold}) must be strictly reachable (min={min_p})"
            );
        }
    }
    assert!(
        !is_percentile_guard_feasible(8, 95.0),
        "N=8 mid-rank ceiling (93.75%) must not be marked feasible for 95th-percentile threshold"
    );
}

#[test]
fn stage2_hypergrowth_compounder_vs_accrual_stuffed_mirage_end_to_end() {
    use crowd_vs_cash::stats::{ForensicTrigger, RegimeThresholds, evaluate_forensic_gate};

    // Build 5 annual XBRL rows for an asset-light hypergrowth compounder:
    // ROIC > 100%, SGI = 2.0 (> 1.8), OCF/NI = 0.78 (> 0.70), positive post-SBC FCF,
    // high Sloan ratio (>= 10%) from tiny lagged Avg_Assets, AR stretch ~19.4% / +10d DSO
    // with expanding gross margin (GMI < 1.0), and net cash accumulation dragging raw Rev/TA.
    let make_rows = |fy25_ocf: f64,
                     fy25_sbc: f64,
                     fy25_ar: f64,
                     fy25_ca: f64,
                     fy25_cogs: f64|
     -> Vec<SecXbrlQuarterRecord> {
        let mut r21 = blank_xbrl_row("2021-12-31", "FY", "2022-02-20");
        r21.revenue_usd = Some(15_000.0);
        r21.cogs_usd = Some(5_400.0);
        r21.operating_income_usd = Some(7_500.0);
        r21.net_income_usd = Some(6_500.0);
        r21.ocf_usd = Some(6_800.0);
        r21.capex_usd = Some(600.0);
        r21.sbc_usd = Some(800.0);
        r21.equity_usd = Some(12_000.0);
        r21.total_debt_usd = Some(3_000.0);
        r21.cash_st_inv_usd = Some(11_000.0);
        r21.total_assets_usd = Some(20_000.0);
        r21.current_assets_usd = Some(14_000.0);
        r21.current_liabilities_usd = Some(3_000.0);
        r21.total_liabilities_usd = Some(8_000.0);
        r21.ppe_net_usd = Some(3_000.0);
        r21.da_usd = Some(500.0);
        r21.sga_usd = Some(1_600.0);
        r21.accounts_receivable_usd = Some(2_000.0);
        r21.diluted_shares = Some(1_000.0);

        let mut r22 = r21.clone();
        r22.period_end = "2022-12-31".into();
        r22.filed_date = Some("2023-02-20".into());
        r22.revenue_usd = Some(22_000.0);
        r22.cogs_usd = Some(7_700.0);
        r22.operating_income_usd = Some(11_500.0);
        r22.net_income_usd = Some(10_000.0);
        r22.ocf_usd = Some(10_200.0);
        r22.equity_usd = Some(17_000.0);
        r22.cash_st_inv_usd = Some(15_000.0);
        r22.total_assets_usd = Some(26_000.0);
        r22.current_assets_usd = Some(19_000.0);
        r22.ppe_net_usd = Some(3_500.0);
        r22.da_usd = Some(600.0);
        r22.sga_usd = Some(2_200.0);
        r22.accounts_receivable_usd = Some(3_000.0);

        let mut r23 = r22.clone();
        r23.period_end = "2023-12-31".into();
        r23.filed_date = Some("2024-02-20".into());
        r23.revenue_usd = Some(36_000.0);
        r23.cogs_usd = Some(11_880.0);
        r23.operating_income_usd = Some(20_000.0);
        r23.net_income_usd = Some(18_000.0);
        r23.ocf_usd = Some(17_500.0);
        r23.equity_usd = Some(25_000.0);
        r23.cash_st_inv_usd = Some(20_000.0);
        r23.total_assets_usd = Some(36_000.0);
        r23.current_assets_usd = Some(27_000.0);
        r23.ppe_net_usd = Some(4_500.0);
        r23.da_usd = Some(800.0);
        r23.sga_usd = Some(3_300.0);
        r23.accounts_receivable_usd = Some(4_800.0);

        let mut r24 = r23.clone();
        r24.period_end = "2024-12-31".into();
        r24.filed_date = Some("2025-02-20".into());
        r24.revenue_usd = Some(65_000.0);
        r24.cogs_usd = Some(19_500.0); // GM = 70%
        r24.operating_income_usd = Some(39_000.0);
        r24.net_income_usd = Some(35_000.0);
        r24.ocf_usd = Some(34_000.0);
        r24.capex_usd = Some(1_500.0);
        r24.sbc_usd = Some(2_500.0);
        r24.equity_usd = Some(42_000.0);
        r24.total_debt_usd = Some(4_000.0);
        r24.cash_st_inv_usd = Some(30_000.0); // net cash = 26B; op_assets ~ 35.3B -> turnover 1.84x
        r24.total_assets_usd = Some(60_000.0); // raw Rev/TA = 1.083x
        r24.current_assets_usd = Some(47_000.0);
        r24.current_liabilities_usd = Some(10_000.0);
        r24.total_liabilities_usd = Some(18_000.0);
        r24.ppe_net_usd = Some(7_000.0);
        r24.da_usd = Some(1_200.0);
        r24.sga_usd = Some(5_300.0);
        r24.accounts_receivable_usd = Some(9_500.0); // DSO = 53.35d

        let mut r25 = r24.clone();
        r25.period_end = "2025-12-31".into();
        r25.filed_date = Some("2026-02-20".into());
        r25.revenue_usd = Some(130_000.0); // SGI = 2.00 (+100% YoY)
        r25.cogs_usd = Some(fy25_cogs);
        r25.operating_income_usd = Some(86_000.0);
        r25.net_income_usd = Some(80_000.0);
        r25.ocf_usd = Some(fy25_ocf);
        r25.capex_usd = Some(3_000.0);
        r25.sbc_usd = Some(fy25_sbc);
        r25.equity_usd = Some(110_000.0);
        r25.total_debt_usd = Some(4_000.0);
        r25.cash_st_inv_usd = Some(86_000.0); // massive net cash buildup (+56B) -> raw Rev/TA drops 1.083x -> 0.963x
        r25.total_assets_usd = Some(135_000.0); // op_assets ~ 55.6B -> op turnover improves 1.84x -> 2.34x!
        r25.current_assets_usd = Some(fy25_ca);
        r25.current_liabilities_usd = Some(16_000.0);
        r25.total_liabilities_usd = Some(25_000.0);
        r25.ppe_net_usd = Some(11_000.0);
        r25.da_usd = Some(2_000.0);
        r25.sga_usd = Some(9_000.0);
        r25.accounts_receivable_usd = Some(fy25_ar);
        r25.diluted_shares = Some(990.0); // slight share shrinkage

        vec![r21, r22, r23, r24, r25]
    };

    // (a) Cash-generative asset-light hypergrowth compounder:
    //     OCF = 62.4B (OCF/NI = 0.78), SBC = 4B (post-SBC FCF = 55.4B > 0),
    //     AR = 22.69B (+19.42% stretch, +10.36d DSO), GM = 74% (expanding, GMI < 1.0),
    //     Sloan = (80B - 62.4B) / 97.5B = 18.05% (>= 10% raw!).
    let compounder_rows = make_rows(62_400.0, 4_000.0, 22_690.0, 110_500.0, 33_800.0);
    let compounder_for = compute_forensics(ForensicsInput {
        rows: &compounder_rows,
        issuer: IssuerClass::GeneralCorporate,
        ..Default::default()
    });
    let roic_med = compounder_for
        .roic
        .as_value()
        .and_then(|r| r.roic_5y_median_pct)
        .expect("roic 5y median");
    assert!(
        roic_med > 100.0,
        "compounder fixture must have ROIC > 100%, got {roic_med}"
    );
    let sloan = compounder_for
        .sloan_accruals
        .as_value()
        .expect("sloan computed");
    assert!(
        sloan.ratio >= 0.10,
        "raw Sloan ratio must exceed 10% via denominator compression, got {}",
        sloan.ratio
    );
    let pio = compounder_for
        .piotroski
        .as_value()
        .expect("piotroski computed");
    assert_eq!(
        pio.components.turnover_improving,
        Some(true),
        "net-cash buildup must not penalize Piotroski operating asset turnover: {pio:?}"
    );
    let ben = compounder_for
        .beneish
        .as_value()
        .expect("beneish computed");
    assert!(
        ben.components.sgi.expect("sgi") > 1.8
            && ben.m_score.expect("raw m") > -1.49
            && ben.m_score_ex_hypergrowth.expect("ex m") <= -1.78,
        "compounder raw Beneish must exceed -1.49 while counterfactual clears -1.78: {ben:?}"
    );

    let quote = MarketQuoteRecord {
        symbol: "CMPD".into(),
        source: "finnhub".into(),
        price: 1_250.0, // MCap = 1,237.5B -> FCF yield = 59.4B / 1237.5B = 4.80% >= 3.0%
        change: None,
        change_pct: None,
        high: None,
        low: None,
        open: None,
        prev_close: None,
        quote_ts: Some(1_797_000_000),
        updated_at: 1_797_000_000,
    };
    let val = compute_valuation_stats(Some(&quote), None, &compounder_rows);
    assert!(
        val.fcf_yield_pct.is_some_and(|y| y >= 3.0),
        "compounder FCF yield must be >= 3.0%, got {:?}",
        val.fcf_yield_pct
    );

    let comp_inputs = EmpiricalFlagInputs {
        valuation: Some(&val),
        forensics: Some(&compounder_for),
        ..Default::default()
    };
    let comp_gate = evaluate_forensic_gate(&comp_inputs, &RegimeThresholds::DEFAULT);
    let comp_flags = evaluate_empirical_flags(&comp_inputs);
    assert!(
        !comp_gate.active && comp_gate.triggers.is_empty(),
        "cash-generative asset-light hypergrowth compounder must pass Stage-2 forensic gate cleanly: {comp_gate:?}"
    );
    assert!(
        !comp_flags.contains(&"sloan_accruals_high".to_string())
            && !comp_flags.contains(&"beneish_m_manipulation_window".to_string())
            && !comp_flags.contains(&"ar_outpacing_revenue".to_string()),
        "compounder empirical flags must suppress false hypergrowth traps: {comp_flags:?}"
    );

    // (b1) True accrual-stuffed hypergrowth mirage: SGI > 1.8 with OCF <= 0.
    let mirage_neg_ocf_rows = make_rows(-5_000.0, 4_000.0, 22_690.0, 110_500.0, 33_800.0);
    let mirage_neg_ocf_for = compute_forensics(ForensicsInput {
        rows: &mirage_neg_ocf_rows,
        issuer: IssuerClass::GeneralCorporate,
        ..Default::default()
    });
    let g_b1 = evaluate_forensic_gate(
        &EmpiricalFlagInputs {
            valuation: Some(&val),
            forensics: Some(&mirage_neg_ocf_for),
            ..Default::default()
        },
        &RegimeThresholds::DEFAULT,
    );
    assert!(
        g_b1.active
            && g_b1.triggers.contains(&ForensicTrigger::SloanAccrualsHigh)
            && g_b1
                .triggers
                .contains(&ForensicTrigger::BeneishMManipulationWindow)
            && g_b1.triggers.contains(&ForensicTrigger::ArOutpacingRevenue)
            && g_b1
                .triggers
                .contains(&ForensicTrigger::UnprofitableCashBurn),
        "hypergrowth mirage with OCF <= 0 must fire all accounting & cash-burn hard gates: {g_b1:?}"
    );

    // (b2) Hypergrowth mirage where SBC turns positive FCF negative (sbc_adj_fcf <= 0).
    let mirage_sbc_rows = make_rows(62_400.0, 60_000.0, 22_690.0, 110_500.0, 33_800.0);
    let mirage_sbc_for = compute_forensics(ForensicsInput {
        rows: &mirage_sbc_rows,
        issuer: IssuerClass::GeneralCorporate,
        ..Default::default()
    });
    let g_b2 = evaluate_forensic_gate(
        &EmpiricalFlagInputs {
            valuation: Some(&val),
            forensics: Some(&mirage_sbc_for),
            ..Default::default()
        },
        &RegimeThresholds::DEFAULT,
    );
    assert!(
        g_b2.active
            && g_b2.triggers.contains(&ForensicTrigger::SloanAccrualsHigh)
            && g_b2
                .triggers
                .contains(&ForensicTrigger::BeneishMManipulationWindow)
            && g_b2
                .triggers
                .contains(&ForensicTrigger::SbcTurnsPositiveFcfNegative),
        "hypergrowth mirage with sbc_adj_fcf <= 0 must keep all hard gates active: {g_b2:?}"
    );

    // (b3) Channel-stuffing mirage: SGI > 1.8 + positive FCF, but bloated DSRI (> 1.46).
    let mirage_dsri_rows = make_rows(62_400.0, 4_000.0, 30_000.0, 110_500.0, 33_800.0);
    let mirage_dsri_for = compute_forensics(ForensicsInput {
        rows: &mirage_dsri_rows,
        issuer: IssuerClass::GeneralCorporate,
        ..Default::default()
    });
    let g_b3 = evaluate_forensic_gate(
        &EmpiricalFlagInputs {
            valuation: Some(&val),
            forensics: Some(&mirage_dsri_for),
            ..Default::default()
        },
        &RegimeThresholds::DEFAULT,
    );
    assert!(
        g_b3.active
            && g_b3.triggers.contains(&ForensicTrigger::SloanAccrualsHigh)
            && g_b3
                .triggers
                .contains(&ForensicTrigger::BeneishMManipulationWindow)
            && g_b3.triggers.contains(&ForensicTrigger::ArOutpacingRevenue),
        "bloated DSRI (> 1.46) mirage must keep Sloan, Beneish, and AR hard gates active: {g_b3:?}"
    );

    // (b4) Soft-asset bloat mirage: SGI > 1.8 + positive FCF, but bloated AQI (> 1.25).
    let mirage_aqi_rows = make_rows(62_400.0, 4_000.0, 22_690.0, 80_000.0, 33_800.0);
    let mirage_aqi_for = compute_forensics(ForensicsInput {
        rows: &mirage_aqi_rows,
        issuer: IssuerClass::GeneralCorporate,
        ..Default::default()
    });
    let g_b4 = evaluate_forensic_gate(
        &EmpiricalFlagInputs {
            valuation: Some(&val),
            forensics: Some(&mirage_aqi_for),
            ..Default::default()
        },
        &RegimeThresholds::DEFAULT,
    );
    assert!(
        g_b4.active
            && g_b4.triggers.contains(&ForensicTrigger::SloanAccrualsHigh)
            && g_b4
                .triggers
                .contains(&ForensicTrigger::BeneishMManipulationWindow)
            && g_b4.triggers.contains(&ForensicTrigger::ArOutpacingRevenue),
        "bloated AQI (> 1.25) mirage must keep Sloan, Beneish, and AR hard gates active: {g_b4:?}"
    );
}

#[tokio::test]
async fn falsification_anchors_deserialize_into_live_enums() {
    use chrono::Utc;
    use crowd_vs_cash::config::AppConfig;
    use crowd_vs_cash::db::repo::TickerMetadata;
    use crowd_vs_cash::mcp::invoke_get_dossier_for_test;
    use crowd_vs_cash::stats::{InsiderRegime, RefinancingTier};
    use serde_json::Value;

    let db = common::db().await;
    let svc = common::svc_with_config(
        AppConfig {
            finnhub_api_key: Some("test-fh".to_string()),
            ..AppConfig::default()
        },
        db.clone(),
    );
    let now_ts = Utc::now().timestamp();

    // 1. D-09: Uncached ticker with allow_stale=true returns explicit unknown_uncached + safe verdicts.
    let uncached =
        invoke_get_dossier_for_test(svc.clone(), "UNCA", Some("summary"), Some(true)).await;
    assert_eq!(
        uncached.is_error,
        Some(false),
        "uncached dossier with allow_stale=true must succeed"
    );
    let uncached_val: Value =
        serde_json::from_str(&uncached.content[0].as_text().unwrap().text).unwrap();
    assert_eq!(
        uncached_val["issuer_class"], "unknown_uncached",
        "D-09: uncached issuer_class must be unknown_uncached"
    );
    assert_eq!(
        uncached_val["triage_bucket"], "uncached_sync_required",
        "D-09: uncached triage_bucket must be uncached_sync_required"
    );
    assert_eq!(
        uncached_val["allowed_verdicts"],
        serde_json::json!(["Consensus Aligned — No Edge", "Avoid / Wait"]),
        "D-09: uncached allowed_verdicts must be restricted"
    );

    // 2. D-10 & D-01: Cached ticker with Unobservable valuation (no forensic gate) never allows
    //    Contrarian Undervalued Divergence, and falsification_anchors deserialize into live enums.
    db.upsert_cached_ticker(&TickerMetadata {
        symbol: "UNOB".into(),
        name: "Unobservable Corp".into(),
        cik: Some("0000101010".into()),
        wiki_slug: None,
        added_at: now_ts,
    })
    .await
    .unwrap();
    db.upsert_market_quote(&MarketQuoteRecord {
        symbol: "UNOB".into(),
        source: "finnhub".into(),
        price: 20.0,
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
    let mut fy = blank_xbrl_row("2025-12-31", "FY", "2026-02-15");
    fy.symbol = "UNOB".into();
    fy.operating_income_usd = Some(50_000_000.0);
    fy.da_usd = Some(10_000_000.0);
    fy.interest_expense_usd = Some(5_000_000.0);
    fy.total_debt_usd = Some(100_000_000.0);
    fy.ocf_usd = Some(60_000_000.0);
    fy.capex_usd = Some(10_000_000.0);
    fy.sbc_usd = Some(5_000_000.0);
    fy.net_income_usd = Some(30_000_000.0);
    fy.total_assets_usd = Some(500_000_000.0);
    fy.updated_at = now_ts;
    db.upsert_sec_xbrl_quarters(std::slice::from_ref(&fy))
        .await
        .unwrap();
    db.upsert_insider_sync_meta(&crowd_vs_cash::db::repo::InsiderSyncMetaRecord {
        symbol: "UNOB".into(),
        skipped_non_issuer_filings: 0,
        truncated_by_fetch_cap: false,
        updated_at: now_ts,
    })
    .await
    .unwrap();

    let dos = invoke_get_dossier_for_test(svc, "UNOB", Some("summary"), Some(true)).await;
    assert_eq!(dos.is_error, Some(false), "cached dossier must succeed");
    let dos_val: Value = serde_json::from_str(&dos.content[0].as_text().unwrap().text).unwrap();
    assert_eq!(
        dos_val["valuation_state"], "unobservable",
        "UNOB valuation_state must be unobservable"
    );
    let verdicts: Vec<&str> = dos_val["allowed_verdicts"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(
        !verdicts.contains(&"Contrarian Undervalued Divergence"),
        "D-10: Unobservable valuation must never allow Contrarian Undervalued Divergence: {verdicts:?}"
    );
    assert_eq!(
        verdicts,
        vec!["Consensus Aligned — No Edge", "Avoid / Wait"],
        "D-10: Unobservable valuation must restrict allowed_verdicts"
    );

    let anchors: Vec<&str> = dos_val["falsification_anchors"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    let ins_anchor = anchors
        .iter()
        .find_map(|a| a.strip_prefix("ins_regime="))
        .expect("falsification_anchors must include ins_regime=");
    assert_ne!(
        ins_anchor, "heavy_selling",
        "D-01: impossible heavy_selling falsifier must be removed"
    );
    let parsed_ins: InsiderRegime = serde_json::from_value(Value::String(ins_anchor.to_string()))
        .expect("ins_regime falsification anchor must deserialize into InsiderRegime");
    assert_eq!(
        parsed_ins,
        InsiderRegime::ClusteredSelling,
        "D-01: ins_regime falsifier must deserialize to ClusteredSelling"
    );

    let refi_anchor = anchors
        .iter()
        .find_map(|a| a.strip_prefix("refinancing_tier="))
        .expect("falsification_anchors must include refinancing_tier=");
    let parsed_refi: RefinancingTier =
        serde_json::from_value(Value::String(refi_anchor.to_string()))
            .expect("refinancing_tier falsification anchor must deserialize into RefinancingTier");
    assert_eq!(
        parsed_refi,
        RefinancingTier::Stressed,
        "refinancing_tier falsifier must deserialize to Stressed"
    );
}

#[tokio::test]
async fn unsynced_cik_is_missing_while_fresh_zero_tx_is_ok_and_stale_tx_is_thin() {
    use chrono::Utc;
    use crowd_vs_cash::config::AppConfig;
    use crowd_vs_cash::db::repo::{InsiderSyncMetaRecord, InsiderTxRecord, TickerMetadata};
    use crowd_vs_cash::mcp::invoke_get_dossier_for_test;
    use crowd_vs_cash::stats::{InsiderEvalContext, compute_insider_stats_with_context};
    use serde_json::Value;

    let now_ts = Utc::now().timestamp();
    let max_sec_ttl_hours = 168.0;

    // 1. Unit-level checks across all 4 states
    let unsynced_with_cik = compute_insider_stats_with_context(
        &[],
        InsiderEvalContext {
            has_cik: true,
            finra_sample_days: 30,
            sync_meta: None,
            cache_freshness: Some((now_ts, max_sec_ttl_hours)),
        },
    );
    assert_eq!(
        unsynced_with_cik.status,
        MetricStatus::Missing,
        "resolved CIK with meta=None and empty txs must be Missing"
    );
    assert_eq!(
        unsynced_with_cik.reason.as_deref(),
        Some("SEC Form 4 never synced"),
        "unsynced CIK must report SEC Form 4 never synced"
    );

    let unresolved_cik = compute_insider_stats_with_context(
        &[],
        InsiderEvalContext {
            has_cik: false,
            finra_sample_days: 30,
            sync_meta: None,
            cache_freshness: Some((now_ts, max_sec_ttl_hours)),
        },
    );
    assert_eq!(
        unresolved_cik.status,
        MetricStatus::Missing,
        "unresolved CIK must be Missing"
    );
    assert_eq!(
        unresolved_cik.reason.as_deref(),
        Some("SEC CIK unresolved"),
        "unresolved CIK must report SEC CIK unresolved"
    );

    let fresh_meta = InsiderSyncMetaRecord {
        symbol: "ZERO".into(),
        skipped_non_issuer_filings: 0,
        truncated_by_fetch_cap: false,
        updated_at: now_ts - 3600,
    };
    let fresh_zero = compute_insider_stats_with_context(
        &[],
        InsiderEvalContext {
            has_cik: true,
            finra_sample_days: 30,
            sync_meta: Some(&fresh_meta),
            cache_freshness: Some((now_ts, max_sec_ttl_hours)),
        },
    );
    assert_eq!(
        fresh_zero.status,
        MetricStatus::Ok,
        "fresh sync_meta with zero txs must be Ok"
    );
    assert!(
        (fresh_zero.discretionary_buys.total_usd - 0.0).abs() < 1e-6,
        "fresh zero-tx discretionary_buys must be 0.0"
    );

    let stale_meta = InsiderSyncMetaRecord {
        symbol: "STAL".into(),
        skipped_non_issuer_filings: 0,
        truncated_by_fetch_cap: false,
        updated_at: now_ts - 200 * 3600,
    };
    let stale_zero = compute_insider_stats_with_context(
        &[],
        InsiderEvalContext {
            has_cik: true,
            finra_sample_days: 30,
            sync_meta: Some(&stale_meta),
            cache_freshness: Some((now_ts, max_sec_ttl_hours)),
        },
    );
    assert_eq!(
        stale_zero.status,
        MetricStatus::Thin,
        "stale sync_meta with zero txs must downgrade to Thin"
    );
    assert_eq!(
        stale_zero.confidence_flag.as_deref(),
        Some("form4_cache_stale"),
        "stale zero-tx must set form4_cache_stale"
    );

    let sample_tx = InsiderTxRecord {
        accession_no: "0001-26-000001".into(),
        line_idx: 0,
        symbol: "STAL".into(),
        filing_date: "2026-12-01".into(),
        trade_date: "2026-12-01".into(),
        insider_name: "JANE DOE".into(),
        insider_title: "CEO".into(),
        tx_code: "P".into(),
        shares: 1000.0,
        price: 50.0,
        usd_value: 50_000.0,
        is_corporate_insider: true,
        ownership_type: "D".into(),
        ..Default::default()
    };
    let stale_with_tx = compute_insider_stats_with_context(
        &[sample_tx],
        InsiderEvalContext {
            has_cik: true,
            finra_sample_days: 30,
            sync_meta: Some(&stale_meta),
            cache_freshness: Some((now_ts, max_sec_ttl_hours)),
        },
    );
    assert_eq!(
        stale_with_tx.status,
        MetricStatus::Thin,
        "stale sync_meta with txs.len() > 0 must still downgrade to Thin"
    );
    assert_eq!(
        stale_with_tx.confidence_flag.as_deref(),
        Some("form4_cache_stale"),
        "stale non-empty Form 4 must set form4_cache_stale"
    );

    // 2. End-to-end MCP check: unsynced CIK omits ins_*_usd; fresh zero-tx with unrelated degraded
    //    edgar_xbrl stays Ok and emits 0.0.
    let db = common::db().await;
    let svc = common::svc_with_config(AppConfig::default(), db.clone());
    for (sym, cik) in [("UNSY", "0000777001"), ("ZERO", "0000777002")] {
        db.upsert_cached_ticker(&TickerMetadata {
            symbol: sym.into(),
            name: format!("{sym} Corp"),
            cik: Some(cik.into()),
            wiki_slug: None,
            added_at: now_ts,
        })
        .await
        .unwrap();
        db.upsert_market_quote(&MarketQuoteRecord {
            symbol: sym.into(),
            source: "finnhub".into(),
            price: 30.0,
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
    }
    db.upsert_insider_sync_meta(&fresh_meta).await.unwrap();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO source_sync_health (scope, source_name, last_good_sync_utc, last_failure_utc, failure_kind, failure_detail)
             VALUES ('ZERO', 'edgar_xbrl', NULL, '2026-12-16T00:00:00Z', 'timeout', '504')",
            [],
        )
    })
    .await
    .unwrap();

    let unsy_res = invoke_get_dossier_for_test(svc.clone(), "UNSY", Some("all"), Some(true)).await;
    assert_eq!(unsy_res.is_error, Some(false), "UNSY dossier must succeed");
    let unsy_val: Value =
        serde_json::from_str(&unsy_res.content[0].as_text().unwrap().text).unwrap();
    assert_eq!(
        unsy_val["positioning"]["ins_status"], "missing",
        "UNSY must report ins_status=missing"
    );
    assert!(
        unsy_val["positioning"]
            .get("ins_disc_buys_90d_usd")
            .is_none(),
        "UNSY must omit ins_disc_buys_90d_usd instead of emitting 0.0"
    );
    assert!(
        unsy_val["positioning"].get("ins_net_90d_usd").is_none(),
        "UNSY must omit ins_net_90d_usd instead of emitting 0.0"
    );
    assert!(
        unsy_val["positioning"].get("ins_regime").is_none(),
        "UNSY must omit ins_regime when ins_status=missing"
    );

    let zero_res = invoke_get_dossier_for_test(svc, "ZERO", Some("all"), Some(true)).await;
    assert_eq!(zero_res.is_error, Some(false), "ZERO dossier must succeed");
    let zero_val: Value =
        serde_json::from_str(&zero_res.content[0].as_text().unwrap().text).unwrap();
    assert_eq!(
        zero_val["positioning"]["ins_status"], "ok",
        "ZERO with fresh meta and degraded edgar_xbrl must stay ok"
    );
    assert!(
        (zero_val["positioning"]["ins_disc_buys_90d_usd"]
            .as_f64()
            .unwrap()
            - 0.0)
            .abs()
            < 1e-6,
        "ZERO must emit confirmed 0.0 ins_disc_buys_90d_usd"
    );
    assert_eq!(
        zero_val["positioning"]["ins_regime"], "quiet",
        "ZERO with fresh sync_meta must emit ins_regime=quiet"
    );
}

#[test]
fn negative_sofr_iorb_never_fires_funding_divergence() {
    use crowd_vs_cash::service::FredSeriesSummary;
    use crowd_vs_cash::stats::evaluate_macro_regime_synthesis_as_of;

    let today = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
    let mk_fred = |id: &str, val: f64, pctl: f64| FredSeriesSummary {
        series_id: id.into(),
        label: id.into(),
        category: "Rates & Credit".into(),
        unit: "bps".into(),
        observation_date: "2026-12-10".into(),
        latest_value: val,
        percentile_52w: Some(pctl),
        ..Default::default()
    };

    for (val, pctl) in [(-2.0, 95.0), (0.0, 95.0), (4.9, 99.0)] {
        let syn = evaluate_macro_regime_synthesis_as_of(
            &[
                mk_fred("BAMLH0A0HYM2", 3.0, 15.0),
                mk_fred("DERIVED_SOFR_IORB_BPS", val, pctl),
            ],
            &[],
            &[],
            None,
            &[],
            &[],
            None,
            Some(today),
        );
        assert!(
            !syn.divergence_flags
                .iter()
                .any(|f| f.contains("Credit vs. funding")),
            "SOFR-IORB={val} bps at {pctl}th pctl must never fire Credit vs. funding: {:?}",
            syn.divergence_flags
        );
    }

    let fire_5bps = evaluate_macro_regime_synthesis_as_of(
        &[
            mk_fred("BAMLH0A0HYM2", 3.0, 15.0),
            mk_fred("DERIVED_SOFR_IORB_BPS", 5.0, 85.0),
        ],
        &[],
        &[],
        None,
        &[],
        &[],
        None,
        Some(today),
    );
    assert!(
        fire_5bps
            .divergence_flags
            .iter()
            .any(|f| f.contains("Credit vs. funding")),
        "SOFR-IORB=5.0 bps at 85th pctl should fire Credit vs. funding"
    );
}

#[test]
fn sparse_apewisdom_mentions_with_missing_wiki_news_yields_unconfirmed_crowd() {
    use crowd_vs_cash::db::repo::RetailChatterRecord;
    use crowd_vs_cash::stats::{
        CrowdState, RegimeThresholds, classify_crowd, compute_news_velocity_stats,
        compute_retail_chatter_stats,
    };

    let base = NaiveDate::from_ymd_opt(2026, 10, 1).unwrap();
    let sync_dates: Vec<String> = (0..45)
        .map(|i| (base + Duration::days(i)).format("%Y-%m-%d").to_string())
        .collect();

    // Only 3 positive days (< MIN_POSITIVE_CHATTER_DAYS = 5), latest day has 0 mentions (not in top-200).
    let sparse_rows: Vec<RetailChatterRecord> = [2, 10, 25]
        .into_iter()
        .map(|idx| RetailChatterRecord {
            symbol: "SPRS".into(),
            trade_date: sync_dates[idx].clone(),
            source: "apewisdom".into(),
            rank: Some(180),
            rank_24h_ago: Some(190),
            mentions_24h: Some(2),
            mentions_24h_ago: Some(1),
            upvotes_24h: Some(3),
            updated_at: 0,
        })
        .collect();

    let chatter = compute_retail_chatter_stats(&sparse_rows, &sync_dates, true);
    assert_eq!(
        chatter.percentile_90d, None,
        "sparse ApeWisdom (<5 positive days) must null percentile_90d"
    );
    assert_eq!(
        chatter.mentions_log_mad_z, None,
        "sparse ApeWisdom (<5 positive days) must null mentions_log_mad_z"
    );
    assert!(
        chatter
            .reason
            .as_deref()
            .is_some_and(|r| r.contains("sparse")),
        "sparse ApeWisdom must emit explicit sparse reason: {:?}",
        chatter.reason
    );

    let wiki_missing = compute_wiki_stats(&[], None, "SPRS", "Sparse");
    let news_missing =
        compute_news_velocity_stats(&[], "rss_local", "SPRS", "Sparse", &[], 0, None);
    let crowd = classify_crowd(
        &EmpiricalFlagInputs {
            wiki: Some(&wiki_missing),
            news_velocity: Some(&news_missing),
            retail_chatter: Some(&chatter),
            as_of: chatter.as_of.as_deref(),
            ..Default::default()
        },
        &RegimeThresholds::DEFAULT,
    );
    assert_eq!(
        crowd,
        CrowdState::Unconfirmed,
        "sparse ApeWisdom with missing wiki/news must yield CrowdState::Unconfirmed, never Cooling"
    );
}

#[test]
fn reit_refinancing_cliff_uses_ebitda_and_ffo_proxy() {
    use crowd_vs_cash::stats::{MetricValue, compute_refinancing_cliff};

    // REIT with negative OCF - CapEx (capex-heavy property acquisitions) but strong FFO (NI + |DA|)
    // and EBITDA (OI + |DA|) must use EBITDA for coverage and reit_ffo_proxy for FCF burden.
    let mut reit_fy = blank_xbrl_row("2025-12-31", "FY", "2026-02-15");
    reit_fy.operating_income_usd = Some(100_000_000.0);
    reit_fy.da_usd = Some(-100_000_000.0); // negative D&A magnitude test -> EBITDA = 200M
    reit_fy.net_income_usd = Some(50_000_000.0); // FFO proxy = 150M
    reit_fy.interest_expense_usd = Some(50_000_000.0); // trailing cov = 200/50 = 4.0x (EBIT alone would be 2.0x)
    reit_fy.total_debt_usd = Some(1_000_000_000.0);
    reit_fy.short_term_debt_usd = Some(400_000_000.0); // 400M * (9% - 5%) = 16M incremental -> 16/150 = 10.67%
    reit_fy.cash_st_inv_usd = Some(50_000_000.0);
    reit_fy.ocf_usd = Some(80_000_000.0);
    reit_fy.capex_usd = Some(200_000_000.0); // OCF - CapEx = -120M (must NOT be used for REIT)

    let res = compute_refinancing_cliff(ForensicsInput {
        rows: &[reit_fy.clone()],
        issuer: IssuerClass::Reit,
        benchmark_5y_treasury_pct: Some(4.0),
        ig_oas_pct: Some(1.0), // 5.0% refi rate -> wait, effective is 5.0%, use higher benchmark
        hy_oas_pct: Some(5.0),
        ..Default::default()
    });
    let prof = res.as_value().expect("REIT refinancing_cliff must compute");
    assert!(
        (prof.trailing_interest_coverage_x - 4.0).abs() < 0.01,
        "REIT trailing coverage must use EBITDA=200M/50M=4.0x, got {}",
        prof.trailing_interest_coverage_x
    );
    assert!(
        !prof.refinancing_cliff,
        "healthy REIT EBITDA/FFO must not falsely trigger cliff from negative OCF-CapEx"
    );

    // Now reprice with high treasury (9.0% + 1.0% = 10.0%): incremental = 400M * 5% = 20M;
    // FFO proxy = 150M -> incremental_interest_pct_fcf = 13.33%; if NI = -70M -> FFO = 30M -> 66.67% > 25% -> cliff!
    let mut stressed_reit = reit_fy.clone();
    stressed_reit.net_income_usd = Some(-70_000_000.0); // FFO proxy = 30M
    let stressed_res = compute_refinancing_cliff(ForensicsInput {
        rows: &[stressed_reit],
        issuer: IssuerClass::Reit,
        benchmark_5y_treasury_pct: Some(9.0),
        ig_oas_pct: Some(1.0),
        ..Default::default()
    });
    let stressed_prof = stressed_res
        .as_value()
        .expect("stressed REIT refinancing_cliff must compute");
    let pct_ffo = stressed_prof
        .incremental_interest_pct_fcf
        .expect("REIT must compute incremental_interest_pct_fcf against reit_ffo_proxy");
    assert!(
        (pct_ffo - 66.67).abs() < 0.1,
        "expected incremental interest / FFO proxy = 66.67%, got {pct_ffo}"
    );
    assert!(
        stressed_prof.refinancing_cliff,
        "REIT with incremental interest > 25% of FFO proxy must trigger refinancing_cliff"
    );

    // Missing D&A on REIT must return Unavailable for operating_income + da.
    let mut missing_da_reit = reit_fy;
    missing_da_reit.da_usd = None;
    let missing_res = compute_refinancing_cliff(ForensicsInput {
        rows: &[missing_da_reit],
        issuer: IssuerClass::Reit,
        ..Default::default()
    });
    assert!(
        matches!(
            missing_res,
            MetricValue::Unavailable { ref missing_inputs }
                if missing_inputs.iter().any(|m| m.contains("DepreciationDepletionAndAmortization"))
        ),
        "REIT missing da_usd must return Unavailable citing D&A: {missing_res:?}"
    );
}

#[tokio::test]
async fn item_203_small_principal_with_distress_indicator_escalates() {
    use chrono::Utc;
    use crowd_vs_cash::config::AppConfig;
    use crowd_vs_cash::db::repo::TickerMetadata;
    use crowd_vs_cash::mcp::invoke_get_dossier_for_test;
    use crowd_vs_cash::stats::{EvComponents, ForensicTrigger, evaluate_forensic_gate};
    use serde_json::Value;

    // 1. Direct gate check: small principal (1% of assets/mcap) + distress indicator == Some(true)
    //    on a levered issuer (debt/EV = 0.35 >= 0.15) must escalate to MaterialDebtShock.
    let mut val = compute_valuation_stats(None, None, &[]);
    val.market_cap_usd = Some(6_500_000_000.0);
    val.enterprise_value_usd = Some(10_000_000_000.0);
    val.ev_components = Some(EvComponents {
        market_cap_usd: Some(6_500_000_000.0),
        total_debt_usd: Some(3_500_000_000.0),
        cash_st_inv_usd: Some(0.0),
        preferred_stock_usd: None,
        minority_interest_usd: None,
        operating_lease_liability_usd: None,
    });
    let mut fy = blank_xbrl_row("2025-12-31", "FY", "2026-02-15");
    fy.symbol = "DSTR".into();
    fy.revenue_usd = Some(2_000_000_000.0);
    fy.operating_income_usd = Some(300_000_000.0);
    fy.net_income_usd = Some(150_000_000.0);
    fy.ocf_usd = Some(250_000_000.0);
    fy.capex_usd = Some(50_000_000.0);
    fy.sbc_usd = Some(10_000_000.0);
    fy.total_assets_usd = Some(10_000_000_000.0);
    fy.total_debt_usd = Some(3_500_000_000.0);
    fy.cash_st_inv_usd = Some(0.0);
    let forensics = compute_forensics(ForensicsInput {
        rows: std::slice::from_ref(&fy),
        issuer: IssuerClass::GeneralCorporate,
        ..Default::default()
    });

    let distress_ev = SecAcuteEventRecord {
        symbol: "DSTR".into(),
        accession_no: "0001-26-000203".into(),
        event_kind: SecAcuteEventKind::Item203DirectFinancialObligation,
        form: "8-K".into(),
        item_code: Some("2.03".into()),
        filing_date: "2026-12-01".into(),
        details: crowd_vs_cash::db::repo::AcuteEventDetails {
            obligation_principal_usd: Some(50_000_000.0), // < 1% of mcap/assets
            obligation_distress_indicator: Some(true),
            ..Default::default()
        },
        updated_at: 0,
        ..Default::default()
    };
    let gate_distress = evaluate_forensic_gate(
        &EmpiricalFlagInputs {
            valuation: Some(&val),
            forensics: Some(&forensics),
            acute_events: Some(std::slice::from_ref(&distress_ev)),
            total_assets_usd: Some(10_000_000_000.0),
            as_of: Some("2026-12-11"),
            ..Default::default()
        },
        &crowd_vs_cash::stats::RegimeThresholds::DEFAULT,
    );
    assert!(
        gate_distress
            .triggers
            .contains(&ForensicTrigger::MaterialDebtShock),
        "small-principal Item 2.03 with obligation_distress_indicator=Some(true) must fire MaterialDebtShock"
    );
    assert!(
        gate_distress.active,
        "MaterialDebtShock must activate forensic_gate"
    );

    let mut non_distress_ev = distress_ev.clone();
    non_distress_ev.details.obligation_distress_indicator = Some(false);
    let gate_routine = evaluate_forensic_gate(
        &EmpiricalFlagInputs {
            valuation: Some(&val),
            forensics: Some(&forensics),
            acute_events: Some(&[non_distress_ev]),
            total_assets_usd: Some(10_000_000_000.0),
            as_of: Some("2026-12-11"),
            ..Default::default()
        },
        &crowd_vs_cash::stats::RegimeThresholds::DEFAULT,
    );
    assert!(
        !gate_routine
            .triggers
            .contains(&ForensicTrigger::MaterialDebtShock),
        "small-principal Item 2.03 with obligation_distress_indicator=Some(false) must remain immaterial"
    );

    // 2. End-to-end MCP dossier check: is_distress_shock=true for both distress_indicator=Some(true)
    //    and large-principal MaterialDebtShock.
    let db = common::db().await;
    let svc = common::svc_with_config(AppConfig::default(), db.clone());
    let now = Utc::now();
    let now_ts = now.timestamp();
    let filing_date = (now.date_naive() - Duration::days(3))
        .format("%Y-%m-%d")
        .to_string();
    db.upsert_cached_ticker(&TickerMetadata {
        symbol: "DSTR".into(),
        name: "Distress Debt Corp".into(),
        cik: Some("0000777203".into()),
        wiki_slug: None,
        added_at: now_ts,
    })
    .await
    .unwrap();
    fy.updated_at = now_ts;
    db.upsert_sec_xbrl_quarters(std::slice::from_ref(&fy))
        .await
        .unwrap();
    db.upsert_market_quote(&MarketQuoteRecord {
        symbol: "DSTR".into(),
        source: "finnhub".into(),
        price: 65.0,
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
        symbol: "DSTR".into(),
        source: "finnhub".into(),
        currency: Some("USD".into()),
        finnhub_industry: Some("Industrials".into()),
        market_cap_usd: Some(6_500_000_000.0),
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
        updated_at: now_ts,
    })
    .await
    .unwrap();
    db.upsert_sec_acute_events(&[SecAcuteEventRecord {
        filing_date,
        updated_at: now_ts,
        ..distress_ev.clone()
    }])
    .await
    .unwrap();

    let res = invoke_get_dossier_for_test(svc.clone(), "DSTR", Some("all"), Some(true)).await;
    assert_eq!(res.is_error, Some(false), "DSTR dossier must succeed");
    let dos_val: Value = serde_json::from_str(&res.content[0].as_text().unwrap().text).unwrap();
    assert_eq!(
        dos_val["forensics"]["forensic_gate_active"], true,
        "DSTR forensic_gate_active must be true"
    );
    assert_eq!(
        dos_val["forensics"]["acute_events_90d"][0]["is_distress_shock"], true,
        "DSTR Item 2.03 acute event must project is_distress_shock=true"
    );

    // Also verify large-principal MaterialDebtShock with distress_indicator=Some(false)
    // sets is_distress_shock=true on Item 2.03 in MCP dossier.
    let mut fy_bigd = fy;
    fy_bigd.symbol = "BIGD".into();
    db.upsert_cached_ticker(&TickerMetadata {
        symbol: "BIGD".into(),
        name: "Big Debt Corp".into(),
        cik: Some("0000777204".into()),
        wiki_slug: None,
        added_at: now_ts,
    })
    .await
    .unwrap();
    db.upsert_sec_xbrl_quarters(&[fy_bigd]).await.unwrap();
    db.upsert_market_quote(&MarketQuoteRecord {
        symbol: "BIGD".into(),
        source: "finnhub".into(),
        price: 65.0,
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
        symbol: "BIGD".into(),
        source: "finnhub".into(),
        currency: Some("USD".into()),
        finnhub_industry: Some("Industrials".into()),
        market_cap_usd: Some(6_500_000_000.0),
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
        updated_at: now_ts,
    })
    .await
    .unwrap();
    db.upsert_sec_acute_events(&[SecAcuteEventRecord {
        symbol: "BIGD".into(),
        accession_no: "0001-26-000204".into(),
        filing_date: (now.date_naive() - Duration::days(3))
            .format("%Y-%m-%d")
            .to_string(),
        details: crowd_vs_cash::db::repo::AcuteEventDetails {
            obligation_principal_usd: Some(1_500_000_000.0),
            obligation_distress_indicator: Some(false),
            ..Default::default()
        },
        updated_at: now_ts,
        ..distress_ev
    }])
    .await
    .unwrap();
    let bigd_res = invoke_get_dossier_for_test(svc, "BIGD", Some("all"), Some(true)).await;
    assert_eq!(bigd_res.is_error, Some(false), "BIGD dossier must succeed");
    let bigd_val: Value =
        serde_json::from_str(&bigd_res.content[0].as_text().unwrap().text).unwrap();
    assert_eq!(
        bigd_val["forensics"]["acute_events_90d"][0]["is_distress_shock"], true,
        "BIGD large-principal MaterialDebtShock Item 2.03 must project is_distress_shock=true"
    );
}

#[tokio::test]
async fn lease_adjusted_net_debt_obeys_additive_sign_identity() {
    use chrono::Utc;
    use crowd_vs_cash::config::AppConfig;
    use crowd_vs_cash::db::repo::TickerMetadata;
    use crowd_vs_cash::mcp::invoke_get_dossier_for_test;
    use serde_json::Value;

    let db = common::db().await;
    let svc = common::svc_with_config(AppConfig::default(), db.clone());
    let now_ts = Utc::now().timestamp();

    // 1. Levered non-retailer (operating_lease > 0, no retailer_leases tag: lease / debt = 5% < 20%)
    // 2. Net-cash issuer with operating leases
    // 3. Issuer with operating_lease == 0.0 -> omitted
    for (sym, cik, debt, cash, lease) in [
        (
            "LEVR",
            "0000888001",
            2_000_000_000.0,
            500_000_000.0,
            100_000_000.0,
        ),
        (
            "NCAS",
            "0000888002",
            200_000_000.0,
            1_000_000_000.0,
            150_000_000.0,
        ),
        ("NOLZ", "0000888003", 500_000_000.0, 100_000_000.0, 0.0),
    ] {
        db.upsert_cached_ticker(&TickerMetadata {
            symbol: sym.into(),
            name: format!("{sym} Corp"),
            cik: Some(cik.into()),
            wiki_slug: None,
            added_at: now_ts,
        })
        .await
        .unwrap();
        db.upsert_market_quote(&MarketQuoteRecord {
            symbol: sym.into(),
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
            symbol: sym.into(),
            source: "finnhub".into(),
            currency: Some("USD".into()),
            finnhub_industry: Some("Industrials".into()),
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
            updated_at: now_ts,
        })
        .await
        .unwrap();
        let mut fy = blank_xbrl_row("2025-12-31", "FY", "2026-02-15");
        fy.symbol = sym.into();
        fy.total_debt_usd = Some(debt);
        fy.cash_st_inv_usd = Some(cash);
        fy.operating_lease_liability_usd = Some(lease);
        fy.updated_at = now_ts;
        db.upsert_sec_xbrl_quarters(&[fy]).await.unwrap();
    }

    for (sym, expected_adj) in [
        ("LEVR", Some(1_600_000_000.0)),
        ("NCAS", Some(-650_000_000.0)),
    ] {
        let res =
            invoke_get_dossier_for_test(svc.clone(), sym, Some("valuation"), Some(true)).await;
        assert_eq!(res.is_error, Some(false), "{sym} dossier must succeed");
        let val: Value = serde_json::from_str(&res.content[0].as_text().unwrap().text).unwrap();
        let nd = val["valuation"]["net_debt_mrq_usd"].as_f64().unwrap();
        let lease = val["valuation"]["operating_lease_mrq_usd"]
            .as_f64()
            .unwrap();
        let adj = val["valuation"]["net_debt_lease_adjusted_usd"]
            .as_f64()
            .expect("issuer with operating_lease > 0 must emit net_debt_lease_adjusted_usd");
        assert!(
            (adj - (nd + lease)).abs() < 1e-2,
            "{sym}: expected net_debt_lease_adjusted_usd == net_debt + lease ({} + {} = {}), got {adj}",
            nd,
            lease,
            nd + lease
        );
        assert!(
            (adj - expected_adj.unwrap()).abs() < 1e-2,
            "{sym}: expected {expected_adj:?}, got {adj}"
        );
        assert!(
            val["valuation"]
                .get("net_cash_lease_adjusted_usd")
                .is_none(),
            "{sym}: deprecated net_cash_lease_adjusted_usd must not be emitted"
        );
    }

    let nolz_res = invoke_get_dossier_for_test(svc, "NOLZ", Some("valuation"), Some(true)).await;
    assert_eq!(nolz_res.is_error, Some(false), "NOLZ dossier must succeed");
    let nolz_val: Value =
        serde_json::from_str(&nolz_res.content[0].as_text().unwrap().text).unwrap();
    assert!(
        nolz_val["valuation"]
            .get("net_debt_lease_adjusted_usd")
            .is_none(),
        "NOLZ with operating_lease == 0.0 must omit net_debt_lease_adjusted_usd"
    );
}
