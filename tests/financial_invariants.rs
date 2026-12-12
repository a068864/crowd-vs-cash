//! Property-based & algebraic invariant tests encoding first-principles financial,
//! accounting, statistical, and SEC XBRL rules across `crowd-vs-cash`.

use chrono::{Duration, NaiveDate};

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
    MetricStatus, PeSuppressionReason, as_of_filed_xbrl, classify_contrarian_regime,
    compute_earnings_stats_with_alignment, compute_eps_revision_stats_with_alignment,
    compute_forensics, compute_valuation_stats, compute_valuation_stats_with_earnings,
    compute_valuation_stats_with_history, compute_wiki_stats, detect_vendor_per_share_alignment,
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
            seller_name: Some("Huang Jen Hsun".to_string()),
            is_10b5_1: Some(false),
            xml_parsed: true,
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
            seller_name: Some("Huang Jen Hsun".to_string()),
            is_10b5_1: Some(false),
            xml_parsed: true,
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
            seller_name: Some("Seller A".to_string()),
            xml_parsed: false,
            updated_at: 1,
            ..Default::default()
        },
        SecAcuteEventRecord {
            symbol: "NVDA".to_string(),
            accession_no: "0004".to_string(),
            event_kind: SecAcuteEventKind::Form144PlannedSale,
            form: "144".to_string(),
            filing_date: "2026-12-02".to_string(),
            seller_name: Some("Seller B".to_string()),
            xml_parsed: false,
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
            is_10b5_1: Some(false),
            xml_parsed: true,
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
            is_10b5_1: Some(false),
            xml_parsed: true,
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
    let eps_rev = compute_eps_revision_stats_with_alignment(&eps_snaps, Some("2026Q4"), alignment);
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
}
