//! Phase 2: Reverse DCF / expectations engine.
//!
//! Inverts a 2-stage free-cash-flow DCF to answer one question: *what growth
//! does the current price already pay for?* All arithmetic is deterministic
//! (monotone bisection) and every output carries typed `MetricValue` semantics.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{
    ExpectationsStance, FcfCagrOutcome, IssuerClass, MetricNullReason, MetricValue, Provenance,
    bisect_monotone, round2, round4,
};

/// Terminal-value assumption for the DCF tail.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum TerminalValue {
    /// FCF at year N × exit equity P/FCF multiple.
    ExitMultiple(f64),
    /// Perpetuity growth beyond year N (`Gordon { growth }`, must be < hurdle rate).
    Gordon {
        #[schemars(
            description = "Perpetual FCF growth rate beyond the explicit window (fraction)."
        )]
        growth: f64,
    },
}

impl TerminalValue {
    #[must_use]
    pub fn as_label(&self) -> String {
        match self {
            TerminalValue::ExitMultiple(m) => format!("exit_{m}x"),
            TerminalValue::Gordon { growth } => format!("gordon_{:.1}pct", growth * 100.0),
        }
    }
}

/// Forward DCF present value of `years` of FCF growing at `fcf_cagr` from
/// `base_fcf_usd`, discounted at `hurdle_rate`, plus the discounted terminal value.
#[must_use]
pub(super) fn forward_dcf(
    base_fcf_usd: f64,
    years: u32,
    hurdle_rate: f64,
    terminal: &TerminalValue,
    fcf_cagr: f64,
) -> f64 {
    let Ok(years_i32) = i32::try_from(years) else {
        return f64::NAN;
    };
    let mut pv = 0.0;
    for t in 1..=years_i32 {
        let fcf_t = base_fcf_usd * (1.0 + fcf_cagr).powi(t);
        pv += fcf_t / (1.0 + hurdle_rate).powi(t);
    }
    let fcf_n = base_fcf_usd * (1.0 + fcf_cagr).powi(years_i32);
    let terminal_value = match terminal {
        TerminalValue::ExitMultiple(m) => m * fcf_n,
        TerminalValue::Gordon { growth } => {
            if (hurdle_rate - growth).abs() <= 1e-12 {
                return f64::NAN;
            }
            fcf_n * (1.0 + growth) / (hurdle_rate - growth)
        }
    };
    pv + terminal_value / (1.0 + hurdle_rate).powi(years_i32)
}

/// Solves for the FCF CAGR the market is implicitly paying for: the growth `g`
/// at which the forward DCF reproduces `target_value_usd` exactly. The target
/// is frame-neutral: the production caller passes equity market cap matched to
/// SBC-adjusted levered equity FCF.
#[must_use]
pub fn implied_fcf_cagr(
    target_value_usd: Option<f64>,
    base_fcf_usd: Option<f64>,
    years: u32,
    hurdle_rate: f64,
    terminal: &TerminalValue,
) -> MetricValue<f64> {
    let Some(target) = target_value_usd.filter(|v| v.is_finite()) else {
        return MetricValue::unavailable(&["target_value_usd"]);
    };
    let Some(base_fcf) = base_fcf_usd.filter(|v| v.is_finite()) else {
        return MetricValue::unavailable(&["base_fcf_usd"]);
    };
    if target <= 0.0 || base_fcf <= 0.0 {
        return MetricValue::NotApplicable {
            reason: if target <= 0.0 {
                "target valuation is not positive".into()
            } else {
                "base free cash flow is not positive".into()
            },
        };
    }
    if years == 0 {
        return MetricValue::NotApplicable {
            reason: "projection window must be at least one year".into(),
        };
    }
    if !hurdle_rate.is_finite() || hurdle_rate <= 0.0 {
        return MetricValue::NotApplicable {
            reason: "hurdle rate must be positive".into(),
        };
    }
    if let TerminalValue::ExitMultiple(m) = terminal
        && (!m.is_finite() || *m < 0.0)
    {
        return MetricValue::NotApplicable {
            reason: "exit multiple must be finite and non-negative".into(),
        };
    }
    if let TerminalValue::Gordon { growth } = terminal
        && (!growth.is_finite() || *growth < 0.0 || *growth >= hurdle_rate)
    {
        return MetricValue::NotApplicable {
            reason: "terminal growth must be in [0, hurdle rate)".into(),
        };
    }
    // Valuation is strictly increasing in g over the search window.
    let lo_val = forward_dcf(base_fcf, years, hurdle_rate, terminal, -0.95);
    let hi_val = forward_dcf(base_fcf, years, hurdle_rate, terminal, 15.0);
    if !lo_val.is_finite() || !hi_val.is_finite() || target < lo_val || target > hi_val {
        return MetricValue::Unavailable {
            missing_inputs: vec!["no_solution_in_search_bounds".into()],
        };
    }
    let root = bisect_monotone(
        |g| forward_dcf(base_fcf, years, hurdle_rate, terminal, g) - target,
        -0.95,
        15.0,
    );
    match root {
        Some(g) => MetricValue::Computed {
            value: round4(g),
            provenance: None,
        },
        None => MetricValue::Unavailable {
            missing_inputs: vec!["solver_failure".into()],
        },
    }
}

/// One sensitivity-matrix cell: implied FCF CAGR under (hurdle rate, terminal assumption).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ImpliedGrowthCell {
    #[schemars(
        description = "Discount rate applied to explicit FCF and terminal value (fraction)."
    )]
    pub hurdle_rate: f64,
    #[schemars(description = "Terminal-value label, e.g. 'exit_18x' or 'gordon_2.5pct'.")]
    pub terminal: String,
    #[schemars(
        description = "Implied equity FCF CAGR the current equity value pays for under this (hurdle, terminal) pair."
    )]
    pub implied_fcf_cagr: MetricValue<f64>,
}

/// Reverse-DCF expectations profile: sensitivity matrix plus the historical gap.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Reverse DCF: equity FCF growth implied by current market cap (matched to SBC-adjusted levered equity FCF, OCF - |CapEx| - SBC, and equity hurdle rates) across a small sensitivity grid, compared with realized 5-year FCF growth."
)]
pub struct ExpectationsStats {
    #[schemars(
        description = "TTM SBC-adjusted base FCF (OCF minus |CapEx| minus SBC) feeding the DCF (USD)."
    )]
    pub base_fcf_usd: MetricValue<f64>,
    #[schemars(description = "Realized 5-year FCF CAGR used as the historical anchor (fraction).")]
    pub historical_fcf_cagr_5y: MetricValue<f64>,
    #[schemars(
        description = "Sensitivity grid: implied FCF CAGR per (hurdle rate, terminal) combination."
    )]
    pub cells: Vec<ImpliedGrowthCell>,
    #[schemars(
        description = "Implied CAGR minus realized 5-year CAGR (fraction, positive = price expects acceleration beyond history); from the base cell (10% hurdle, exit 18x)."
    )]
    pub expectations_gap: MetricValue<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Base cell (10% hurdle, exit 18x) implied equity FCF CAGR expressed as 0..100 percentage points (e.g. 14.5 = 14.5%)."
    )]
    pub base_implied_fcf_cagr_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Realized 5-year FCF CAGR expressed as 0..100 percentage points (e.g. 8.2 = 8.2%)."
    )]
    pub historical_fcf_cagr_5y_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Expectations gap (base implied CAGR minus realized 5y CAGR) in percentage points (positive = priced for acceleration beyond history)."
    )]
    pub expectations_gap_pp: Option<f64>,
    #[serde(default)]
    #[schemars(
        description = "Pre-classified reverse-DCF expectations stance vs historical growth."
    )]
    pub stance: ExpectationsStance,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Typed reason when expectations_gap_pp is unavailable.")]
    pub gap_null_reason: Option<MetricNullReason>,
}

const HURDLE_RATES: [f64; 2] = [0.10, 0.12];
const TERMINALS: [TerminalValue; 3] = [
    TerminalValue::ExitMultiple(12.0),
    TerminalValue::ExitMultiple(18.0),
    TerminalValue::Gordon { growth: 0.025 },
];
const PROJECTION_YEARS: u32 = 10;

/// Builds the expectations profile. Free-cash-flow DCFs do not describe banks,
/// insurers, or REITs (capital structure / depreciation conventions differ),
/// so those issuers get a typed `NotApplicable` rather than a number.
#[must_use]
pub fn compute_expectations(
    market_cap_usd: Option<f64>,
    base_fcf_usd: Option<f64>,
    historical_fcf_cagr_5y: Option<f64>,
    issuer: IssuerClass,
    provenance: Option<Provenance>,
) -> MetricValue<ExpectationsStats> {
    let outcome = match historical_fcf_cagr_5y.filter(|v| v.is_finite()) {
        Some(v) => FcfCagrOutcome::Computed(v),
        None => FcfCagrOutcome::InsufficientHistory {
            have: 0,
            need: 6,
            detail: "missing 5y FCF history".to_string(),
        },
    };
    compute_expectations_with_cagr_outcome(
        market_cap_usd,
        base_fcf_usd,
        outcome,
        issuer,
        provenance,
    )
}

#[must_use]
pub fn compute_expectations_with_cagr_outcome(
    market_cap_usd: Option<f64>,
    base_fcf_usd: Option<f64>,
    historical_fcf_cagr_outcome: FcfCagrOutcome,
    issuer: IssuerClass,
    provenance: Option<Provenance>,
) -> MetricValue<ExpectationsStats> {
    let historical_fcf_cagr_5y = historical_fcf_cagr_outcome.value();
    match issuer {
        IssuerClass::BankOrInsurer | IssuerClass::Reit => {
            return MetricValue::NotApplicable {
                reason: format!(
                    "free-cash-flow DCF framework does not apply to {} issuers",
                    issuer.as_str()
                ),
            };
        }
        IssuerClass::GeneralCorporate => {}
    }
    let Some(base_fcf) = base_fcf_usd.filter(|v| v.is_finite()) else {
        return MetricValue::unavailable(&["base_fcf_usd"]);
    };
    if base_fcf <= 0.0 {
        return MetricValue::NotApplicable {
            reason: "base free cash flow is not positive".into(),
        };
    }
    let Some(market_cap) = market_cap_usd.filter(|v| v.is_finite()) else {
        return MetricValue::unavailable(&["market_cap_usd"]);
    };
    if market_cap <= 0.0 {
        return MetricValue::NotApplicable {
            reason: "equity valuation is not positive".into(),
        };
    }
    let cells: Vec<ImpliedGrowthCell> = HURDLE_RATES
        .iter()
        .flat_map(|&hurdle| {
            TERMINALS.iter().map(move |terminal| ImpliedGrowthCell {
                hurdle_rate: hurdle,
                terminal: terminal.as_label(),
                implied_fcf_cagr: implied_fcf_cagr(
                    Some(market_cap),
                    Some(base_fcf),
                    PROJECTION_YEARS,
                    hurdle,
                    terminal,
                ),
            })
        })
        .collect();
    // Base cell for the headline gap: 10% hurdle, exit 18x.
    let base_implied = cells
        .iter()
        .find(|c| (c.hurdle_rate - 0.10).abs() < f64::EPSILON && c.terminal == "exit_18x")
        .and_then(|c| c.implied_fcf_cagr.as_value().copied());
    let gap = match (
        base_implied,
        historical_fcf_cagr_5y.filter(|v| v.is_finite()),
    ) {
        (Some(implied), Some(historical)) => MetricValue::Computed {
            value: round4(implied - historical),
            provenance: provenance.clone(),
        },
        (Some(_), None) => MetricValue::unavailable(&["historical_fcf_cagr_5y"]),
        (None, _) => MetricValue::unavailable(&["no_solution_in_search_bounds"]),
    };
    let historical_clean = historical_fcf_cagr_5y.filter(|v| v.is_finite());
    let base_implied_fcf_cagr_pct = base_implied.map(|v| round2(v * 100.0));
    let historical_fcf_cagr_5y_pct = historical_clean.map(|v| round2(v * 100.0));
    let expectations_gap_pp = match (base_implied, historical_clean) {
        (Some(implied), Some(historical)) => Some(round2((implied - historical) * 100.0)),
        _ => None,
    };
    MetricValue::Computed {
        value: ExpectationsStats {
            base_fcf_usd: MetricValue::Computed {
                value: base_fcf,
                provenance: provenance.clone(),
            },
            historical_fcf_cagr_5y: match historical_clean {
                Some(v) => MetricValue::Computed {
                    value: v,
                    provenance: provenance.clone(),
                },
                None => MetricValue::unavailable(&["historical_fcf_cagr_5y"]),
            },
            cells,
            expectations_gap: gap,
            base_implied_fcf_cagr_pct,
            historical_fcf_cagr_5y_pct,
            expectations_gap_pp,
            stance: match expectations_gap_pp {
                Some(v) if v > 0.0 => ExpectationsStance::AccelerationPriced,
                Some(v) if v < 0.0 => ExpectationsStance::DecelerationPriced,
                _ => ExpectationsStance::Neutral,
            },
            gap_null_reason: match (base_implied, &historical_fcf_cagr_outcome) {
                (Some(_), FcfCagrOutcome::Computed(_)) => None,
                (None, _) => Some(MetricNullReason::OutOfBounds {
                    detail: "implied FCF growth out of solver bounds".to_string(),
                }),
                (Some(_), FcfCagrOutcome::InsufficientHistory { detail, .. }) => {
                    Some(MetricNullReason::InsufficientHistory {
                        detail: detail.clone(),
                    })
                }
                (Some(_), FcfCagrOutcome::NonPositiveBaseOrTerminal { detail }) => {
                    Some(MetricNullReason::NotApplicableNegativeBase {
                        detail: detail.clone(),
                    })
                }
            },
        },
        provenance,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pv(base: f64, g: f64, r: f64, years: u32, terminal: &TerminalValue) -> f64 {
        forward_dcf(base, years, r, terminal, g)
    }

    #[test]
    fn round_trip_recovers_growth_from_value() {
        let base = 500.0;
        let terminal = TerminalValue::ExitMultiple(18.0);
        let ev = pv(base, 0.08, 0.10, 10, &terminal);
        let implied = implied_fcf_cagr(Some(ev), Some(base), 10, 0.10, &terminal);
        match implied {
            MetricValue::Computed { value, .. } => assert!((value - 0.08).abs() < 1e-6),
            other => panic!("expected computed, got {other:?}"),
        }
    }

    #[test]
    fn implied_growth_falls_as_ev_rises() {
        let base = 300.0;
        let terminal = TerminalValue::Gordon { growth: 0.025 };
        let low = implied_fcf_cagr(Some(2_000.0), Some(base), 10, 0.10, &terminal);
        let high = implied_fcf_cagr(Some(6_000.0), Some(base), 10, 0.10, &terminal);
        let l = low.as_value().copied().unwrap();
        let h = high.as_value().copied().unwrap();
        assert!(h > l, "higher EV must imply higher growth: {l} vs {h}");
    }

    #[test]
    fn negative_or_missing_fcf_is_not_applicable() {
        let t = TerminalValue::ExitMultiple(15.0);
        assert!(matches!(
            implied_fcf_cagr(Some(1_000.0), Some(-50.0), 10, 0.10, &t),
            MetricValue::NotApplicable { .. }
        ));
        assert!(matches!(
            implied_fcf_cagr(None, Some(100.0), 10, 0.10, &t),
            MetricValue::Unavailable { .. }
        ));
        assert!(matches!(
            implied_fcf_cagr(Some(1_000.0), None, 10, 0.10, &t),
            MetricValue::Unavailable { .. }
        ));
    }

    #[test]
    fn gordon_terminal_above_hurdle_is_rejected() {
        let t = TerminalValue::Gordon { growth: 0.13 };
        assert!(matches!(
            implied_fcf_cagr(Some(1_000.0), Some(100.0), 10, 0.12, &t),
            MetricValue::NotApplicable { .. }
        ));
    }

    #[test]
    fn absurd_ev_is_unavailable_not_fabricated() {
        let t = TerminalValue::ExitMultiple(18.0);
        assert!(matches!(
            implied_fcf_cagr(Some(1.0e15), Some(10.0), 10, 0.10, &t),
            MetricValue::Unavailable { .. }
        ));
    }

    #[test]
    fn expectations_matrix_and_gap_for_gc_issuer() {
        let prov = Provenance {
            accession_no: "0000000000-25-000001".into(),
            form: "10-K".into(),
            filed_date: "2025-02-01".into(),
            period_end: "2024-12-31".into(),
            xbrl_tags: vec![],
            edgar_url: String::new(),
        };
        let out = compute_expectations(
            Some(20_000.0),
            Some(1_000.0),
            Some(0.12),
            IssuerClass::GeneralCorporate,
            Some(prov),
        );
        let stats = out.as_value().unwrap();
        assert_eq!(stats.cells.len(), 6);
        assert!(stats.cells.iter().all(|c| c.implied_fcf_cagr.is_computed()));
        match &stats.expectations_gap {
            MetricValue::Computed { value, .. } => {
                assert!(value.is_finite());
            }
            other => panic!("expected computed gap, got {other:?}"),
        }
    }

    #[test]
    fn bank_issuer_is_not_applicable_not_computed() {
        let out = compute_expectations(
            Some(1.0e6),
            Some(50.0),
            Some(0.1),
            IssuerClass::BankOrInsurer,
            None,
        );
        assert!(matches!(out, MetricValue::NotApplicable { .. }));
    }

    #[test]
    fn missing_ev_fcf_reports_unavailable_inputs() {
        let out =
            compute_expectations(None, Some(100.0), None, IssuerClass::GeneralCorporate, None);
        match out {
            MetricValue::Unavailable { missing_inputs } => {
                assert!(missing_inputs.iter().any(|m| m == "market_cap_usd"));
            }
            other => panic!("expected unavailable, got {other:?}"),
        }
    }
}
