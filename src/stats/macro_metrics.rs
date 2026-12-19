use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDate, Weekday};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::cli_format::{
    fmt_f64_commas, fmt_i64, fmt_pctl_short, fmt_signed_f64, fmt_signed_f64_commas, join_present,
    round_f64_i64, sanitize_market_title,
};
use crate::db::repo::{CftcCotRecord, MacroSeriesObservationRecord};
use crate::service::FredSeriesSummary;
use crate::sources::fred::FredSeriesSpec;

use super::{
    COT_SPLIT_MIN_DIV_PP, CftcCotStats, CrossVenueMacroMarket, ImpliedFedMeetingPath, MetricStatus,
    round2,
};

pub const DERIVED_NET_LIQUIDITY_SPEC: FredSeriesSpec = FredSeriesSpec {
    id: "DERIVED_NET_LIQUIDITY",
    label: "US Net Liquidity (WALCL-TGA-RRP)",
    category: "Liquidity",
    unit: "USD bn",
    scale_divisor: 1.0,
};

pub const DERIVED_HY_IG_SPREAD_SPEC: FredSeriesSpec = FredSeriesSpec {
    id: "DERIVED_HY_IG_SPREAD",
    label: "HY-IG Credit Spread",
    category: "Rates & Credit",
    unit: "%",
    scale_divisor: 1.0,
};

pub const DERIVED_SOFR_IORB_SPEC: FredSeriesSpec = FredSeriesSpec {
    id: "DERIVED_SOFR_IORB_BPS",
    label: "SOFR-IORB Funding Spread",
    category: "Rates & Credit",
    unit: "bps",
    scale_divisor: 1.0,
};

pub const DERIVED_VIX_VIX3M_SPEC: FredSeriesSpec = FredSeriesSpec {
    id: "DERIVED_VIX_VIX3M_RATIO",
    label: "VIX / VIX3M Term Structure",
    category: "Volatility",
    unit: "ratio",
    scale_divisor: 1.0,
};

/// Computes US Net Liquidity (`WALCL - WTREGEN - RRPONTSYD`) in USD bn aligned to weekly `WALCL`
/// observation dates using the latest same-week `WTREGEN` (<=3d lag) and `RRPONTSYD` (<=5d lag)
/// values on or before each date.
#[must_use]
pub fn compute_net_liquidity_series(
    walcl: &[MacroSeriesObservationRecord],
    wtregen: &[MacroSeriesObservationRecord],
    rrpontsyd: &[MacroSeriesObservationRecord],
) -> Vec<MacroSeriesObservationRecord> {
    let walcl_pts = parse_sorted_observations(walcl);
    let tga_pts = parse_sorted_observations(wtregen);
    let rrp_pts = parse_sorted_observations(rrpontsyd);
    if walcl_pts.is_empty() || tga_pts.is_empty() || rrp_pts.is_empty() {
        return Vec::new();
    }
    let fetched_at = walcl
        .iter()
        .chain(wtregen)
        .chain(rrpontsyd)
        .map(|r| r.fetched_at)
        .max()
        // zero-fill: no rows -> epoch 0 marks "unknown fetch time"
        .unwrap_or(0);

    let mut out = Vec::new();
    for (date, walcl_val) in walcl_pts {
        // WALCL and WTREGEN share the same weekly H.4.1 Wednesday release (3d tolerates holiday
        // shifts without pairing week t WALCL with week t-1 WTREGEN).
        let Some(tga_val) = latest_on_or_before(&tga_pts, date, 3) else {
            continue;
        };
        // RRPONTSYD is a daily business-day series (5d covers holiday-extended weekends).
        let Some(rrp_val) = latest_on_or_before(&rrp_pts, date, 5) else {
            continue;
        };
        let net_liq = walcl_val - tga_val - rrp_val;
        if !net_liq.is_finite() {
            continue;
        }
        out.push(MacroSeriesObservationRecord {
            series_id: DERIVED_NET_LIQUIDITY_SPEC.id.to_string(),
            observation_date: date.format("%Y-%m-%d").to_string(),
            value: round2(net_liq),
            fetched_at,
        });
    }
    out
}

/// Computes the HY-IG corporate credit spread (`BAMLH0A0HYM2 - BAMLC0A0CM`) in percentage points.
#[must_use]
pub fn compute_hy_ig_spread_series(
    hy_oas: &[MacroSeriesObservationRecord],
    ig_oas: &[MacroSeriesObservationRecord],
) -> Vec<MacroSeriesObservationRecord> {
    align_pair_observations(DERIVED_HY_IG_SPREAD_SPEC.id, hy_oas, ig_oas, 0, |hy, ig| {
        round2(hy - ig)
    })
}

/// Computes the SOFR-IORB overnight funding stress spread `(SOFR - IORB) * 100` in basis points.
#[must_use]
pub fn compute_sofr_iorb_spread_series(
    sofr: &[MacroSeriesObservationRecord],
    iorb: &[MacroSeriesObservationRecord],
) -> Vec<MacroSeriesObservationRecord> {
    align_pair_observations(DERIVED_SOFR_IORB_SPEC.id, sofr, iorb, 0, |s, i| {
        round2((s - i) * 100.0)
    })
}

/// Computes the VIX / VIX3M volatility term-structure ratio (`VIXCLS / VIX3M`).
/// Values >= 1.00 indicate backwardation (acute near-term stress); 0.85..1.00 indicates normal contango; < 0.85 indicates steep contango.
#[must_use]
pub fn compute_vix_vix3m_ratio_series(
    vix: &[MacroSeriesObservationRecord],
    vix3m: &[MacroSeriesObservationRecord],
) -> Vec<MacroSeriesObservationRecord> {
    align_pair_observations(DERIVED_VIX_VIX3M_SPEC.id, vix, vix3m, 0, |spot, three_m| {
        if three_m > 0.0 {
            crate::stats::math::round3(spot / three_m)
        } else {
            f64::NAN
        }
    })
}

fn align_pair_observations<F>(
    series_id: &str,
    primary: &[MacroSeriesObservationRecord],
    secondary: &[MacroSeriesObservationRecord],
    max_lag_days: i64,
    combine: F,
) -> Vec<MacroSeriesObservationRecord>
where
    F: Fn(f64, f64) -> f64,
{
    let p_pts = parse_sorted_observations(primary);
    let s_pts = parse_sorted_observations(secondary);
    if p_pts.is_empty() || s_pts.is_empty() {
        return Vec::new();
    }
    let fetched_at = primary
        .iter()
        .chain(secondary)
        .map(|r| r.fetched_at)
        .max()
        // zero-fill: no rows -> epoch 0 marks "unknown fetch time"
        .unwrap_or(0);

    let mut out = Vec::new();
    for (date, p_val) in p_pts {
        let Some(s_val) = latest_on_or_before(&s_pts, date, max_lag_days) else {
            continue;
        };
        let value = combine(p_val, s_val);
        if !value.is_finite() {
            continue;
        }
        out.push(MacroSeriesObservationRecord {
            series_id: series_id.to_string(),
            observation_date: date.format("%Y-%m-%d").to_string(),
            value,
            fetched_at,
        });
    }
    out
}

fn parse_sorted_observations(rows: &[MacroSeriesObservationRecord]) -> Vec<(NaiveDate, f64)> {
    let mut pts: Vec<(NaiveDate, f64)> = rows
        .iter()
        .filter(|r| r.value.is_finite())
        .filter_map(|r| {
            NaiveDate::parse_from_str(&r.observation_date, "%Y-%m-%d")
                .ok()
                .map(|d| (d, r.value))
        })
        .collect();
    pts.sort_by_key(|(d, _)| *d);
    // Keep the last observation per date when duplicate observation_date rows exist.
    pts.reverse();
    pts.dedup_by_key(|(d, _)| *d);
    pts.reverse();
    pts
}

fn latest_on_or_before(
    pts: &[(NaiveDate, f64)],
    target: NaiveDate,
    max_lag_days: i64,
) -> Option<f64> {
    let floor = target - Duration::days(max_lag_days);
    let pos = pts.partition_point(|(d, _)| *d <= target);
    pos.checked_sub(1)
        .and_then(|i| (pts[i].0 >= floor).then_some(pts[i].1))
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Yield curve slope classification over the trailing 4 weeks (bull/bear steepening or flattening)."
)]
pub struct YieldCurveState {
    #[schemars(description = "Curve spread identifier ('2s10s' or '3m10s').")]
    pub curve: String,
    #[schemars(description = "Source FRED series ID ('T10Y2Y' or 'T10Y3M').")]
    pub series_id: String,
    #[schemars(description = "Latest yield curve spread in percentage points.")]
    pub latest_spread_pct: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "4-week change in spread (percentage points).")]
    pub change_4w_pp: Option<f64>,
    #[schemars(description = "True when the spread is below zero (inverted).")]
    pub inverted: bool,
    #[schemars(
        description = "4-week regime: bull_steepening, bear_steepening, bull_flattening, bear_flattening, steepening, flattening, unchanged, or unknown."
    )]
    pub regime: String,
    #[schemars(description = "Human-readable regime label (e.g., 'Bull steepening').")]
    pub regime_label: String,
}

/// Classifies 2s10s (`T10Y2Y`) and 3m10s (`T10Y3M`) yield curve states over the trailing 4 weeks.
/// Uses the exact curve identity `Δspread = Δlong - Δshort` to recover both leg moves from the
/// long-end yield proxy (`DFII10 + T5YIFR`, or `DFII10`), or `SOFR` for `3m10s`, classifying bull
/// (net yields falling) vs. bear (net yields rising) via the midpoint shift `(Δlong + Δshort) / 2`.
pub fn compute_yield_curve_states(fred: &[FredSeriesSummary]) -> Vec<YieldCurveState> {
    let find = |id: &str| fred.iter().find(|s| s.series_id == id);
    let aligned = |leg: &FredSeriesSummary, spread: &FredSeriesSummary| -> bool {
        match (
            NaiveDate::parse_from_str(&leg.observation_date, "%Y-%m-%d"),
            NaiveDate::parse_from_str(&spread.observation_date, "%Y-%m-%d"),
        ) {
            (Ok(ld), Ok(sd)) => (ld - sd).num_days().abs() <= 5,
            _ => false,
        }
    };

    let mut out = Vec::new();
    for (curve, id, allow_sofr_short) in [("2s10s", "T10Y2Y", false), ("3m10s", "T10Y3M", true)] {
        let Some(series) = find(id) else {
            continue;
        };
        let change = series.change_4w.filter(|v| v.is_finite());

        // Prefer exact nominal DGS10, else DFII10 + T10YIE, else DFII10 + T5YIFR, else DFII10,
        // requiring leg dates within 5 days of the spread date.
        let leg_delta = |leg_id: &str| {
            find(leg_id)
                .filter(|leg| aligned(leg, series))
                .and_then(|s| s.change_4w.filter(|v| v.is_finite()))
        };
        let long_delta_4w = leg_delta("DGS10").or_else(|| {
            match (
                leg_delta("DFII10"),
                leg_delta("T10YIE").or_else(|| leg_delta("T5YIFR")),
            ) {
                (Some(real_d), Some(infl_d)) => Some(real_d + infl_d),
                (Some(real_d), None) => Some(real_d),
                _ => None,
            }
        });
        let sofr_delta_4w = leg_delta("SOFR");

        // Recover midpoint shift `(Δlong + Δshort) / 2` via `Δspread = Δlong - Δshort`.
        // Negative => bull (rates falling), positive => bear (rates rising).
        let midpoint_delta_4w = change.and_then(|d_spread| {
            if let Some(d_long) = long_delta_4w {
                Some(d_long - d_spread / 2.0)
            } else if allow_sofr_short {
                sofr_delta_4w.map(|d_short| d_short + d_spread / 2.0)
            } else {
                None
            }
        });

        let (regime, regime_label) = match change {
            None => ("unknown", "Insufficient 4w history"),
            Some(d) if d > 0.02 => match midpoint_delta_4w {
                Some(mid) if mid < -0.02 => ("bull_steepening", "Bull steepening"),
                Some(mid) if mid > 0.02 => ("bear_steepening", "Bear steepening"),
                _ => ("steepening", "Steepening"),
            },
            Some(d) if d < -0.02 => match midpoint_delta_4w {
                Some(mid) if mid < -0.02 => ("bull_flattening", "Bull flattening"),
                Some(mid) if mid > 0.02 => ("bear_flattening", "Bear flattening"),
                _ => ("flattening", "Flattening"),
            },
            Some(_) => ("unchanged", "Flat / unchanged"),
        };

        out.push(YieldCurveState {
            curve: curve.to_string(),
            series_id: id.to_string(),
            latest_spread_pct: round2(series.latest_value),
            change_4w_pp: change.map(round2),
            inverted: series.latest_value < 0.0,
            regime: regime.to_string(),
            regime_label: regime_label.to_string(),
        });
    }
    out
}

/// Objective stance of the Copper/Gold cross-asset signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Objective stance: growth_favored, fear_favored, or balanced.")]
pub enum CopperGoldStance {
    #[default]
    Balanced,
    GrowthFavored,
    FearFavored,
}

impl CopperGoldStance {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Balanced => "balanced",
            Self::GrowthFavored => "growth_favored",
            Self::FearFavored => "fear_favored",
        }
    }
}

impl std::fmt::Display for CopperGoldStance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Copper/Gold growth-versus-fear cross-asset signal derived from CFTC positioning and optional spot/futures price ratio."
)]
pub struct CopperGoldMetric {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "CFTC Copper non-commercial net positioning (% of open interest).")]
    pub copper_net_pct_oi: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "CFTC Gold non-commercial net positioning (% of open interest).")]
    pub gold_net_pct_oi: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Copper minus Gold net % OI positioning spread (percentage points).")]
    pub positioning_spread_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "CFTC Copper 52-week positioning percentile (0..100).")]
    pub copper_percentile_52w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "CFTC Gold 52-week positioning percentile (0..100).")]
    pub gold_percentile_52w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Optional Copper/Gold spot price ratio when price series are available."
    )]
    pub price_ratio: Option<f64>,
    #[schemars(description = "Objective stance: growth_favored, fear_favored, or balanced.")]
    pub stance: CopperGoldStance,
    #[schemars(
        description = "Factual one-line summary of the Copper vs. Gold growth/fear signal."
    )]
    pub summary: String,
}

/// Computes the Copper/Gold growth-vs-fear cross-asset metric from CFTC positioning (and optional
/// copper/gold prices when provided).
pub fn compute_copper_gold_metric(
    cot: &[CftcCotStats],
    copper_price: Option<f64>,
    gold_price: Option<f64>,
) -> Option<CopperGoldMetric> {
    let copper = cot.iter().find(|c| c.contract_code == "085692");
    let gold = cot.iter().find(|c| c.contract_code == "088691");
    let price_ratio = match (copper_price, gold_price) {
        (Some(c), Some(g)) if c.is_finite() && g.is_finite() && c > 0.0 && g > 0.0 => {
            Some(round2(c / g * 1000.0) / 1000.0)
        }
        _ => None,
    };

    let copper_pct = copper.and_then(|c| c.noncomm_net_pct_oi);
    let gold_pct = gold.and_then(|g| g.noncomm_net_pct_oi);
    if copper_pct.is_none() && gold_pct.is_none() && price_ratio.is_none() {
        return None;
    }

    let spread = match (copper_pct, gold_pct) {
        (Some(c), Some(g)) if c.is_finite() && g.is_finite() => Some(round2(c - g)),
        _ => None,
    };
    let c_pctl = copper.and_then(|c| c.percentile_52w);
    let g_pctl = gold.and_then(|g| g.percentile_52w);
    let copper_display = copper_pct.map(round2);
    let gold_display = gold_pct.map(round2);

    let growth_signal = spread.is_some_and(|s| s >= 10.0)
        || (c_pctl.is_some_and(|c| c >= 70.0) && g_pctl.is_some_and(|g| g <= 30.0));
    let fear_signal = spread.is_some_and(|s| s <= -10.0)
        || (c_pctl.is_some_and(|c| c <= 30.0) && g_pctl.is_some_and(|g| g >= 70.0));
    let stance = match (growth_signal, fear_signal) {
        (true, false) => CopperGoldStance::GrowthFavored,
        (false, true) => CopperGoldStance::FearFavored,
        _ => CopperGoldStance::Balanced,
    };

    let summary = match (copper_display, gold_display, spread) {
        (Some(c), Some(g), Some(s)) => format!(
            "Copper {c:+.2}% OI vs. Gold {g:+.2}% OI (spread {s:+.2} pp; {})",
            stance.as_str().replace('_', " ")
        ),
        _ => format!("Copper/Gold stance: {}", stance.as_str().replace('_', " ")),
    };

    Some(CopperGoldMetric {
        copper_net_pct_oi: copper_pct,
        gold_net_pct_oi: gold_pct,
        positioning_spread_pp: spread,
        copper_percentile_52w: c_pctl,
        gold_percentile_52w: g_pctl,
        price_ratio,
        stance,
        summary,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum MacroDiffWindow {
    #[serde(rename = "7d")]
    Days7,
    #[serde(rename = "30d")]
    Days30,
}

impl MacroDiffWindow {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "7d" => Some(Self::Days7),
            "30d" => Some(Self::Days30),
            _ => None,
        }
    }

    #[must_use]
    pub fn days(self) -> i64 {
        match self {
            Self::Days7 => 7,
            Self::Days30 => 30,
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Days7 => "7d",
            Self::Days30 => "30d",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MacroSeriesDiff {
    pub series_id: String,
    pub label: String,
    pub unit: String,
    pub latest_date: String,
    pub latest_value: f64,
    pub prior_date: String,
    pub prior_value: f64,
    pub delta: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MacroCotDiff {
    pub contract_code: String,
    pub market_name: String,
    pub latest_date: String,
    pub prior_date: String,
    pub net_contracts_delta: f64,
    pub net_pct_oi_delta_pp: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Historical snapshot comparison showing what moved in FRED/Treasury indicators and CFTC COT positioning over a 7d or 30d lookback."
)]
pub struct MacroHistoricalDiff {
    pub window: String,
    pub target_date: String,
    pub fred_changes: Vec<MacroSeriesDiff>,
    pub cot_changes: Vec<MacroCotDiff>,
}

/// Computes historical diffs across FRED/derived/Treasury observation histories and CFTC COT history.
#[must_use]
pub fn compute_macro_historical_diff(
    window: MacroDiffWindow,
    as_of_date: NaiveDate,
    series_histories: &[(FredSeriesSpec, Vec<MacroSeriesObservationRecord>)],
    cot_histories: &[(&str, &str, Vec<CftcCotRecord>)],
) -> MacroHistoricalDiff {
    let target_date = as_of_date - Duration::days(window.days());
    let tolerance_days = match window {
        MacroDiffWindow::Days7 => 7,
        MacroDiffWindow::Days30 => 10,
    };

    let mut fred_changes = Vec::new();
    for (spec, rows) in series_histories {
        let pts: Vec<(NaiveDate, f64)> = parse_sorted_observations(rows)
            .into_iter()
            .filter(|(d, _)| *d <= as_of_date)
            .collect();
        let Some((latest_d, latest_v)) = pts.last().copied() else {
            continue;
        };
        let series_target = latest_d - Duration::days(window.days());
        // Allow up to 2 days shorter on 30d window so monthly series (e.g., Feb 1 -> Mar 1 = 28d)
        // do not drop out every March.
        let ceiling = match window {
            MacroDiffWindow::Days30 => series_target + Duration::days(2),
            MacroDiffWindow::Days7 => series_target,
        };
        let floor = series_target - Duration::days(tolerance_days);
        let prior = pts
            .iter()
            .rev()
            .skip(1)
            .find(|(d, _)| *d < latest_d && *d <= ceiling && *d >= floor)
            .copied();
        if let Some((prior_d, prior_v)) = prior {
            let delta = round2(latest_v - prior_v);
            if delta.is_finite() && delta.abs() >= 1e-4 {
                fred_changes.push(MacroSeriesDiff {
                    series_id: spec.id.to_string(),
                    label: spec.label.to_string(),
                    unit: spec.unit.to_string(),
                    latest_date: latest_d.format("%Y-%m-%d").to_string(),
                    latest_value: round2(latest_v),
                    prior_date: prior_d.format("%Y-%m-%d").to_string(),
                    prior_value: round2(prior_v),
                    delta,
                });
            }
        }
    }

    let mut cot_changes = Vec::new();
    for (code, name, rows) in cot_histories {
        let mut by_date: BTreeMap<NaiveDate, &CftcCotRecord> = BTreeMap::new();
        for r in rows {
            if !r.open_interest.is_finite() || r.open_interest <= 0.0 || !r.noncomm_net.is_finite()
            {
                continue;
            }
            if let Ok(d) = NaiveDate::parse_from_str(&r.report_date, "%Y-%m-%d")
                && d <= as_of_date
            {
                by_date.insert(d, r);
            }
        }
        let sorted: Vec<(NaiveDate, &CftcCotRecord)> = by_date.into_iter().collect();
        let Some(&(latest_d, latest)) = sorted.last() else {
            continue;
        };
        let prior =
            super::math::nearest_prior_by_date(&sorted, latest_d, window.days(), tolerance_days, |_| {
                true
            })
            .map(|(_, &r)| r);

        if let Some(prev) = prior {
            let latest_pct = (latest.noncomm_net / latest.open_interest) * 100.0;
            let prev_pct = (prev.noncomm_net / prev.open_interest) * 100.0;
            let net_delta = round2(latest.noncomm_net - prev.noncomm_net);
            let pct_delta = round2(latest_pct - prev_pct);
            if net_delta.is_finite()
                && pct_delta.is_finite()
                && (net_delta.abs() >= 1.0 || pct_delta.abs() >= 0.05)
            {
                cot_changes.push(MacroCotDiff {
                    contract_code: (*code).to_string(),
                    market_name: (*name).to_string(),
                    latest_date: latest.report_date.clone(),
                    prior_date: prev.report_date.clone(),
                    net_contracts_delta: net_delta,
                    net_pct_oi_delta_pp: pct_delta,
                });
            }
        }
    }

    cot_changes.sort_by(|a, b| {
        b.net_pct_oi_delta_pp
            .abs()
            .total_cmp(&a.net_pct_oi_delta_pp.abs())
    });

    MacroHistoricalDiff {
        window: window.label().to_string(),
        target_date: target_date.format("%Y-%m-%d").to_string(),
        fred_changes,
        cot_changes,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Next scheduled US macro economic catalyst date (FOMC, CPI, NFP, or PCE)."
)]
pub struct MacroCatalystDate {
    pub event: String,
    pub description: String,
    pub date: String,
    pub days_away: i64,
    #[schemars(
        description = "Origin of schedule date: 'fred', 'fomc_schedule', or 'estimated_schedule'."
    )]
    pub source: String,
    #[serde(default)]
    pub is_imminent: bool,
    #[serde(default)]
    pub is_estimated: bool,
}

/// Builds the upcoming FOMC, CPI, NFP, and PCE catalyst calendar, using the official Federal
/// Reserve Day-2 decision calendar for FOMC and preferring official FRED release dates for
/// CPI/NFP/PCE with US-holiday-aware deterministic fallbacks.
#[must_use]
pub fn build_upcoming_macro_catalysts(
    today: NaiveDate,
    fred_dates: &BTreeMap<String, NaiveDate>,
) -> Vec<MacroCatalystDate> {
    let (fomc_date, fomc_source) = next_fomc_decision_date(today);
    let mut out = Vec::with_capacity(4);
    let days_away = (fomc_date - today).num_days();
    out.push(MacroCatalystDate {
        event: "FOMC".to_string(),
        description: "FOMC Rate Decision".to_string(),
        date: fomc_date.format("%Y-%m-%d").to_string(),
        days_away,
        source: fomc_source.to_string(),
        is_imminent: days_away <= 7,
        is_estimated: fomc_source == "estimated_schedule",
    });

    type EventSpec = (&'static str, &'static str, fn(NaiveDate) -> NaiveDate);
    let specs: &[EventSpec] = &[
        ("CPI", "Consumer Price Index", next_estimated_cpi_date),
        ("NFP", "Employment Situation (NFP)", next_estimated_nfp_date),
        (
            "PCE",
            "Personal Income & Outlays (PCE)",
            next_estimated_pce_date,
        ),
    ];

    for (event, desc, fallback_fn) in specs {
        let (date, source) = match fred_dates.get(*event).copied().filter(|d| *d >= today) {
            Some(d) => (d, "fred"),
            None => (fallback_fn(today), "estimated_schedule"),
        };
        let days_away = (date - today).num_days();
        out.push(MacroCatalystDate {
            event: (*event).to_string(),
            description: (*desc).to_string(),
            date: date.format("%Y-%m-%d").to_string(),
            days_away,
            source: source.to_string(),
            is_imminent: days_away <= 7,
            is_estimated: source == "estimated_schedule",
        });
    }
    out.sort_by_key(|c| (c.days_away, c.event.clone()));
    out
}

/// Official Federal Reserve FOMC Day-2 rate-decision dates (federalreserve.gov/monetarypolicy/fomccalendars.htm).
const SCHEDULED_FOMC: &[(i32, u32, u32)] = &[
    (2025, 1, 29),
    (2025, 3, 19),
    (2025, 5, 7),
    (2025, 6, 18),
    (2025, 7, 30),
    (2025, 9, 17),
    (2025, 10, 29),
    (2025, 12, 10),
    (2026, 1, 28),
    (2026, 3, 18),
    (2026, 4, 29),
    (2026, 6, 17),
    (2026, 7, 29),
    (2026, 9, 16),
    (2026, 10, 28),
    (2026, 12, 9),
    (2027, 1, 27),
    (2027, 3, 17),
    (2027, 4, 28),
    (2027, 6, 9),
    (2027, 7, 28),
    (2027, 9, 15),
    // Oct 26-27, 2027 is designated a Monetary Policy Strategy Meeting (not a rate decision).
    (2027, 11, 17),
    (2028, 1, 26),
];

/// Returns the official scheduled FOMC Day-2 rate-decision date for `(year, month)` when listed.
#[must_use]
pub fn fomc_decision_date_for_month(year: i32, month: u32) -> Option<NaiveDate> {
    SCHEDULED_FOMC
        .iter()
        .find(|&&(y, m, _)| y == year && m == month)
        .and_then(|&(y, m, d)| NaiveDate::from_ymd_opt(y, m, d))
}

/// Returns true when an FOMC meeting label (`"YYYY-MM"` or `"Mon YYYY"`) precedes `today`
/// (or shares `today`'s month after that month's scheduled FOMC decision day).
#[must_use]
pub fn is_fomc_meeting_past(meeting: &str, today: NaiveDate) -> bool {
    let trimmed = meeting.trim();
    let ym = if let Some((y_s, m_s)) = trimmed.split_once('-')
        && let (Ok(y), Ok(m)) = (y_s.parse::<i32>(), m_s.parse::<u32>())
        && (1..=12).contains(&m)
    {
        Some((y, m))
    } else {
        let mut parts = trimmed.split_whitespace();
        match (parts.next(), parts.next()) {
            (Some(mon_s), Some(y_s)) if parts.next().is_none() => {
                let y = y_s.parse::<i32>().ok();
                let m = match mon_s.to_ascii_lowercase().as_str() {
                    "jan" | "january" => Some(1),
                    "feb" | "february" => Some(2),
                    "mar" | "march" => Some(3),
                    "apr" | "april" => Some(4),
                    "may" => Some(5),
                    "jun" | "june" => Some(6),
                    "jul" | "july" => Some(7),
                    "aug" | "august" => Some(8),
                    "sep" | "september" => Some(9),
                    "oct" | "october" => Some(10),
                    "nov" | "november" => Some(11),
                    "dec" | "december" => Some(12),
                    _ => None,
                };
                y.zip(m)
            }
            _ => None,
        }
    };
    let Some((y, m)) = ym else {
        return false;
    };
    is_fomc_year_month_past(y, m, today)
}

pub(crate) fn is_fomc_year_month_past(year: i32, month: u32, today: NaiveDate) -> bool {
    let cur_ym = (today.year(), today.month());
    if (year, month) < cur_ym {
        return true;
    }
    if (year, month) == cur_ym
        && let Some(decision_date) = fomc_decision_date_for_month(year, month)
    {
        return decision_date < today;
    }
    false
}

#[expect(
    clippy::unwrap_used,
    reason = "calendar date built from validated constants"
)]
fn next_fomc_decision_date(today: NaiveDate) -> (NaiveDate, &'static str) {
    for &(y, m, d) in SCHEDULED_FOMC {
        if let Some(dt) = NaiveDate::from_ymd_opt(y, m, d)
            && dt >= today
        {
            return (dt, "fomc_schedule");
        }
    }
    // Generic 6-week Wednesday cadence fallback beyond the published Fed schedule.
    let mut candidate = NaiveDate::from_ymd_opt(2028, 1, 26).unwrap();
    while candidate < today {
        candidate += Duration::weeks(6);
    }
    (candidate, "estimated_schedule")
}

fn estimated_nfp_for_month(year: i32, month: u32) -> NaiveDate {
    let first_fri = nth_weekday_of_month(year, month, Weekday::Fri, 1);
    // BLS shifts Employment Situation to the second Friday when the first Friday is a US federal holiday.
    if is_us_federal_holiday(first_fri) {
        first_fri + Duration::days(7)
    } else {
        first_fri
    }
}

fn next_estimated_nfp_date(today: NaiveDate) -> NaiveDate {
    let this_month = estimated_nfp_for_month(today.year(), today.month());
    if this_month >= today {
        this_month
    } else {
        let (ny, nm) = next_month(today.year(), today.month());
        estimated_nfp_for_month(ny, nm)
    }
}

fn next_estimated_cpi_date(today: NaiveDate) -> NaiveDate {
    let this_month = next_business_day(nth_weekday_of_month(
        today.year(),
        today.month(),
        Weekday::Wed,
        2,
    ));
    if this_month >= today {
        this_month
    } else {
        let (ny, nm) = next_month(today.year(), today.month());
        next_business_day(nth_weekday_of_month(ny, nm, Weekday::Wed, 2))
    }
}

fn next_estimated_pce_date(today: NaiveDate) -> NaiveDate {
    let this_month = next_business_day(last_weekday_of_month(
        today.year(),
        today.month(),
        Weekday::Fri,
    ));
    if this_month >= today {
        this_month
    } else {
        let (ny, nm) = next_month(today.year(), today.month());
        next_business_day(last_weekday_of_month(ny, nm, Weekday::Fri))
    }
}

fn next_business_day(mut date: NaiveDate) -> NaiveDate {
    while matches!(date.weekday(), Weekday::Sat | Weekday::Sun) || is_us_federal_holiday(date) {
        date += Duration::days(1);
    }
    date
}

/// Returns true if `date` is an observed US federal holiday (OPM rules).
#[must_use]
pub fn is_us_federal_holiday(date: NaiveDate) -> bool {
    let y = date.year();
    date == observed_fixed_holiday(y, 1, 1)
        || date == observed_fixed_holiday(y + 1, 1, 1)
        || date == nth_weekday_of_month(y, 1, Weekday::Mon, 3)
        || date == nth_weekday_of_month(y, 2, Weekday::Mon, 3)
        || date == last_weekday_of_month(y, 5, Weekday::Mon)
        || date == observed_fixed_holiday(y, 6, 19)
        || date == observed_fixed_holiday(y, 7, 4)
        || date == nth_weekday_of_month(y, 9, Weekday::Mon, 1)
        || date == nth_weekday_of_month(y, 10, Weekday::Mon, 2)
        || date == observed_fixed_holiday(y, 11, 11)
        || date == nth_weekday_of_month(y, 11, Weekday::Thu, 4)
        || date == observed_fixed_holiday(y, 12, 25)
}

#[expect(
    clippy::unwrap_used,
    reason = "calendar date built from validated constants"
)]
fn observed_fixed_holiday(year: i32, month: u32, day: u32) -> NaiveDate {
    let dt = NaiveDate::from_ymd_opt(year, month, day).unwrap();
    match dt.weekday() {
        Weekday::Sat => dt - Duration::days(1),
        Weekday::Sun => dt + Duration::days(1),
        _ => dt,
    }
}

fn next_month(year: i32, month: u32) -> (i32, u32) {
    if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    }
}

#[expect(
    clippy::unwrap_used,
    reason = "calendar date built from validated constants"
)]
fn nth_weekday_of_month(year: i32, month: u32, weekday: Weekday, nth: u32) -> NaiveDate {
    let first = NaiveDate::from_ymd_opt(year, month, 1).unwrap();
    let offset = (i64::from(weekday.num_days_from_monday())
        - i64::from(first.weekday().num_days_from_monday()))
    .rem_euclid(7);
    first + Duration::days(offset + i64::from(nth.saturating_sub(1)) * 7)
}

#[expect(
    clippy::unwrap_used,
    reason = "calendar date built from validated constants"
)]
fn last_weekday_of_month(year: i32, month: u32, weekday: Weekday) -> NaiveDate {
    let (ny, nm) = next_month(year, month);
    let last = NaiveDate::from_ymd_opt(ny, nm, 1).unwrap() - Duration::days(1);
    let back = (i64::from(last.weekday().num_days_from_monday())
        - i64::from(weekday.num_days_from_monday()))
    .rem_euclid(7);
    last - Duration::days(back)
}

#[derive(Clone, Copy)]
enum CmpOp {
    Ge,
    Gt,
    Lt,
    Le,
}

impl CmpOp {
    const fn matches(self, value: f64, threshold: f64) -> bool {
        match self {
            Self::Ge => value >= threshold,
            Self::Gt => value > threshold,
            Self::Lt => value < threshold,
            Self::Le => value <= threshold,
        }
    }
}

struct FredBandSpec {
    series_ids: &'static [&'static str],
    rules: &'static [(CmpOp, f64, &'static str)],
    default_band: &'static str,
}

const fn band(
    series_ids: &'static [&'static str],
    rules: &'static [(CmpOp, f64, &'static str)],
    default_band: &'static str,
) -> FredBandSpec {
    FredBandSpec {
        series_ids,
        rules,
        default_band,
    }
}

const FRED_LEVEL_BANDS: &[FredBandSpec] = &[
    band(
        &["SAHMREALTIME"],
        &[(CmpOp::Ge, 0.50, "recession_trigger_active"), (CmpOp::Ge, 0.30, "watch_cooling")],
        "benign",
    ),
    band(
        &["ICSA"],
        &[(CmpOp::Gt, 300_000.0, "stressed"), (CmpOp::Ge, 225_000.0, "watch_cooling")],
        "benign",
    ),
    band(
        &["CCSA"],
        &[(CmpOp::Gt, 2_000_000.0, "stressed"), (CmpOp::Ge, 1_800_000.0, "watch_cooling")],
        "benign",
    ),
    band(
        &["BAMLH0A0HYM2"],
        &[(CmpOp::Gt, 8.0, "distress"), (CmpOp::Gt, 5.0, "stressed"), (CmpOp::Ge, 3.5, "neutral")],
        "tight",
    ),
    band(
        &["BAMLC0A0CM"],
        &[(CmpOp::Gt, 2.5, "distress"), (CmpOp::Gt, 1.5, "stressed"), (CmpOp::Ge, 1.0, "neutral")],
        "tight",
    ),
    band(
        &["DERIVED_HY_IG_SPREAD"],
        &[(CmpOp::Gt, 4.0, "stressed"), (CmpOp::Ge, 2.5, "neutral")],
        "tight",
    ),
    band(
        &["NFCI"],
        &[(CmpOp::Gt, 0.50, "stressed"), (CmpOp::Gt, 0.0, "tighter_than_avg")],
        "loose",
    ),
    band(
        &["DFII10"],
        &[(CmpOp::Gt, 2.50, "very_restrictive"), (CmpOp::Gt, 2.00, "restrictive"), (CmpOp::Ge, 0.50, "neutral")],
        "accommodative",
    ),
    band(
        &["T10Y2Y", "T10Y3M"],
        &[(CmpOp::Lt, 0.0, "inverted"), (CmpOp::Le, 0.50, "flat"), (CmpOp::Le, 1.00, "normal")],
        "steep",
    ),
    band(
        &["T5YIFR"],
        &[(CmpOp::Gt, 2.60, "unanchored_upside"), (CmpOp::Ge, 2.00, "anchored")],
        "disinflationary",
    ),
    band(
        &["DERIVED_SOFR_IORB_BPS"],
        &[(CmpOp::Ge, 10.0, "funding_pressure"), (CmpOp::Gt, 0.0, "normal")],
        "abundant",
    ),
    band(
        &["VIXCLS"],
        &[(CmpOp::Gt, 30.0, "panic"), (CmpOp::Gt, 20.0, "elevated"), (CmpOp::Ge, 15.0, "neutral")],
        "complacent",
    ),
    band(
        &["DERIVED_VIX_VIX3M_RATIO"],
        &[(CmpOp::Ge, 1.00, "backwardation"), (CmpOp::Ge, 0.85, "normal_contango")],
        "steep_contango",
    ),
];

// (series_id, op, threshold, calm_anchor, stressed_anchor)
const FRED_ANCHOR_SPECS: &[(&str, CmpOp, f64, &str, &str)] = &[
    ("SAHMREALTIME", CmpOp::Ge, 0.50, "SAHMREALTIME>=0.50", "SAHMREALTIME<0.50"),
    ("ICSA", CmpOp::Gt, 300_000.0, "ICSA>300000", "ICSA<=300000"),
    ("CCSA", CmpOp::Gt, 2_000_000.0, "CCSA>2000000", "CCSA<=2000000"),
    ("BAMLH0A0HYM2", CmpOp::Gt, 5.0, "BAMLH0A0HYM2>5.0", "BAMLH0A0HYM2<=5.0"),
    ("NFCI", CmpOp::Gt, 0.50, "NFCI>0.50", "NFCI<=0.50"),
    ("T10Y3M", CmpOp::Lt, 0.0, "T10Y3M<0.0", "T10Y3M>=0.0"),
    ("VIXCLS", CmpOp::Gt, 20.0, "VIXCLS>20.0", "VIXCLS<=20.0"),
];

/// Deterministic absolute-level historical band for core FRED / Cboe / derived macro series.
/// Anchors 52-week percentiles to historical reality (e.g., `NFCI < 0.00` stays `loose` even at
/// a 95th 52w percentile; `HY OAS < 3.50%` stays `tight`).
#[must_use]
pub fn classify_fred_level_band(series_id: &str, value: f64) -> Option<&'static str> {
    if !value.is_finite() {
        return None;
    }
    let spec = FRED_LEVEL_BANDS
        .iter()
        .find(|s| s.series_ids.contains(&series_id))?;
    Some(
        spec.rules
            .iter()
            .find(|(op, threshold, _)| op.matches(value, *threshold))
            .map_or(spec.default_band, |(_, _, b)| *b),
    )
}

/// Deterministic falsification boundary anchors for the core macro series emitted in MCP payloads,
/// matching [`classify_fred_level_band`] cutoffs (stress-side thresholds).
#[must_use]
pub fn fred_level_band_anchors(series_id: &str) -> Option<&'static str> {
    FRED_ANCHOR_SPECS
        .iter()
        .find(|(id, ..)| *id == series_id)
        .map(|(_, _, _, calm, _)| *calm)
}

/// State- and direction-aware falsification boundary anchor for a core macro series given its
/// current observation `value`. Always returns an unbreached boundary matching
/// [`classify_fred_level_band`]: the stress-trigger cutoff when calm, or the normalization /
/// disconfirmation cutoff when the stress/inversion trigger is already active.
#[must_use]
pub fn fred_level_band_anchor_for_value(series_id: &str, value: f64) -> Option<&'static str> {
    if !value.is_finite() {
        return None;
    }
    let &(_, op, threshold, calm, stressed) = FRED_ANCHOR_SPECS
        .iter()
        .find(|(id, ..)| *id == series_id)?;
    Some(if op.matches(value, threshold) {
        stressed
    } else {
        calm
    })
}

/// Claudia Sahm Gate 1 labor supply vs. demand decomposition status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Factual classification: sahm_active_unconfirmed_by_layoffs, sahm_active_layoff_confirmed, low_hire_low_fire_freeze, cooling_watch, benign_expansion, or unavailable."
)]
pub enum SahmLaborStatus {
    SahmActiveLayoffConfirmed,
    SahmActiveUnconfirmedByLayoffs,
    LowHireLowFireFreeze,
    CoolingWatch,
    BenignExpansion,
    #[default]
    Unavailable,
}

impl SahmLaborStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SahmActiveLayoffConfirmed => "sahm_active_layoff_confirmed",
            Self::SahmActiveUnconfirmedByLayoffs => "sahm_active_unconfirmed_by_layoffs",
            Self::LowHireLowFireFreeze => "low_hire_low_fire_freeze",
            Self::CoolingWatch => "cooling_watch",
            Self::BenignExpansion => "benign_expansion",
            Self::Unavailable => "unavailable",
        }
    }
}

impl std::fmt::Display for SahmLaborStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Stage state across the macro causal transmission chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Stage state: restrictive, inverted, inverted_and_restrictive, stressed, tightening, cooling, benign, divergent, aligned, neutral, or unavailable."
)]
pub enum TransmissionStageState {
    InvertedAndRestrictive,
    Inverted,
    Restrictive,
    Neutral,
    Stressed,
    Tightening,
    Benign,
    Cooling,
    Divergent,
    Aligned,
    #[default]
    Unavailable,
}

impl TransmissionStageState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvertedAndRestrictive => "inverted_and_restrictive",
            Self::Inverted => "inverted",
            Self::Restrictive => "restrictive",
            Self::Neutral => "neutral",
            Self::Stressed => "stressed",
            Self::Tightening => "tightening",
            Self::Benign => "benign",
            Self::Cooling => "cooling",
            Self::Divergent => "divergent",
            Self::Aligned => "aligned",
            Self::Unavailable => "unavailable",
        }
    }
}

impl std::fmt::Display for TransmissionStageState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Claudia Sahm Gate 1: separates mechanical Sahm Rule threshold crossings from layoff-confirmed demand destruction vs. labor-supply expansion or low-hire/low-fire freezes."
)]
pub struct SahmLaborDecomposition {
    #[schemars(
        description = "Factual classification: sahm_active_unconfirmed_by_layoffs, sahm_active_layoff_confirmed, low_hire_low_fire_freeze, cooling_watch, benign_expansion, or unavailable."
    )]
    pub status: SahmLaborStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest SAHMREALTIME value (percentage points).")]
    pub sahm_realtime_pp: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest weekly Initial Jobless Claims (ICSA, persons).")]
    pub icsa_latest: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "4-week change in Initial Jobless Claims (persons).")]
    pub icsa_change_4w: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "52-week empirical percentile of ICSA (0..100).")]
    pub icsa_pctl_52w: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest weekly Continued Jobless Claims (CCSA, persons).")]
    pub ccsa_latest: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "4-week change in Continued Jobless Claims (persons).")]
    pub ccsa_change_4w: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "52-week empirical percentile of CCSA (0..100).")]
    pub ccsa_pctl_52w: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Explicit warning when a mechanical recession rule (Sahm >= 0.50 pp) lacks layoff confirmation in ICSA."
    )]
    pub mechanical_rule_confounder: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "One stage in the macro causal transmission chain.")]
pub struct TransmissionLink {
    #[schemars(
        description = "Stage state: restrictive, inverted, inverted_and_restrictive, stressed, tightening, cooling, benign, divergent, aligned, neutral, or unavailable."
    )]
    pub state: TransmissionStageState,
    #[schemars(description = "Concise factual readout of the active series at this stage.")]
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(
        description = "FRED or derived series IDs contributing to this transmission stage."
    )]
    pub series_used: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Claudia Sahm Gate 2: four-stage causal transmission chain from rates/policy through credit/plumbing and labor demand to market pricing."
)]
pub struct MacroTransmissionChain {
    #[schemars(
        description = "Stage 1: yield curve slope/regime, real yields, and 5y5y inflation expectations."
    )]
    pub policy_and_rates: TransmissionLink,
    #[schemars(
        description = "Stage 2: corporate credit spreads, financial conditions, repo funding, and net liquidity."
    )]
    pub credit_and_plumbing: TransmissionLink,
    #[schemars(
        description = "Stage 3: Sahm Rule, initial layoffs (ICSA), and continued claims (CCSA)."
    )]
    pub labor_demand: TransmissionLink,
    #[schemars(
        description = "Stage 4: forward prediction-market recession/Fed odds reconciled against hard data."
    )]
    pub market_pricing_vs_data: TransmissionLink,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Deterministic Claudia Sahm-grounded labor decomposition, causal transmission chain, and structural confounders (zero synthetic scores)."
)]
pub struct MacroDiagnostics {
    #[schemars(
        description = "Supply-vs-demand labor market decomposition guarding against mechanical Sahm Rule misfires."
    )]
    pub labor_decomposition: SahmLaborDecomposition,
    #[schemars(
        description = "Four-stage causal transmission chain across rates, credit/plumbing, labor, and market pricing."
    )]
    pub transmission_chain: MacroTransmissionChain,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(
        description = "Structural CFTC COT confounders (such as UST 10Y/2Y cash-futures basis trades) that must be discounted before reading fast/slow splits as macro panic."
    )]
    pub cot_structural_caveats: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(
        description = "Prediction-market contracts or FOMC meetings whose end_date/meeting precedes as_of_utc."
    )]
    pub expired_or_stale_contracts: Vec<String>,
}

/// Minimum remaining days until `end_date` for a recession contract to be preferred
/// as forward-looking when longer-horizon active contracts exist.
const RECESSION_FORWARD_MIN_DAYS: i64 = 90;
/// Cross-venue recession probability (%) considered elevated when hard labor data is calm.
const RECESSION_ODDS_HIGH_CALM_PCT: f64 = 35.0;
/// Cross-venue recession probability (%) considered complacent when layoffs confirm cooling.
const RECESSION_ODDS_LOW_CONFIRMED_PCT: f64 = 20.0;
/// Cross-venue recession probability (%) considered complacent when Sahm Rule (>= 0.50 pp) is active.
const RECESSION_ODDS_LOW_SAHM_PCT: f64 = 25.0;
pub const CONFLICTING_MACRO_TRANSMISSION_SIGNALS: &str =
    "conflicting_macro_transmission_signals";

/// True when hard labor data still looks benign (`benign_expansion` / `benign`) while another
/// transmission stage or cross-source synthesis flag signals tightening, stress, or divergence.
#[must_use]
pub fn has_conflicting_macro_transmission_signals(
    labor_status: SahmLaborStatus,
    transmission: Option<&MacroTransmissionChain>,
    divergence_flags: &[String],
) -> bool {
    let ts_conflict = transmission.is_some_and(|ts| {
        let benign_labor = labor_status == SahmLaborStatus::BenignExpansion
            || ts.labor_demand.state == TransmissionStageState::Benign;
        let any_tightening = [
            ts.policy_and_rates.state,
            ts.credit_and_plumbing.state,
            ts.labor_demand.state,
            ts.market_pricing_vs_data.state,
        ]
        .into_iter()
        .any(|s| {
            matches!(
                s,
                TransmissionStageState::Stressed
                    | TransmissionStageState::Tightening
                    | TransmissionStageState::Inverted
                    | TransmissionStageState::InvertedAndRestrictive
                    | TransmissionStageState::Divergent
            )
        });
        benign_labor && any_tightening
    });
    let synthesis_conflict = divergence_flags
        .iter()
        .any(|f| f.starts_with("Narrative vs. labor:") || f.starts_with("Credit vs. funding:"));
    ts_conflict || synthesis_conflict
}

/// Placeholder summary when no prediction-market data is available for diagnostics.
pub(crate) const MARKET_PRICING_UNAVAILABLE_SUMMARY: &str =
    "Prediction-market macro pricing unavailable";

fn parse_iso_date_prefix(raw: Option<&str>) -> Option<NaiveDate> {
    raw.and_then(|s| s.get(..10))
        .and_then(|prefix| NaiveDate::parse_from_str(prefix, "%Y-%m-%d").ok())
}

fn compare_market_priority(
    a: &CrossVenueMacroMarket,
    b: &CrossVenueMacroMarket,
) -> std::cmp::Ordering {
    super::markets::cross_venue_sort_volume(a)
        .total_cmp(&super::markets::cross_venue_sort_volume(b))
        .then_with(|| a.venues.len().cmp(&b.venues.len()))
        .then_with(|| b.title.cmp(&a.title))
}

/// Selects the active cross-venue recession contract for diagnostic comparison,
/// excluding expired contracts and preferring forward-horizon markets (>= 90 days out)
/// over near-settled calendar-year contracts.
#[must_use]
pub(crate) fn select_diagnostic_recession_market(
    markets: &[CrossVenueMacroMarket],
    as_of_date: Option<NaiveDate>,
) -> Option<&CrossVenueMacroMarket> {
    let active: Vec<&CrossVenueMacroMarket> = markets
        .iter()
        .filter(|m| {
            m.category.eq_ignore_ascii_case("Recession")
                && as_of_date.is_none_or(|today| {
                    parse_iso_date_prefix(m.end_date.as_deref()).is_none_or(|end| end >= today)
                })
        })
        .collect();
    if let Some(today) = as_of_date
        && let Some(forward) = active
            .iter()
            .copied()
            .filter(|m| {
                parse_iso_date_prefix(m.end_date.as_deref())
                    .is_some_and(|end| (end - today).num_days() >= RECESSION_FORWARD_MIN_DAYS)
            })
            .max_by(|a, b| compare_market_priority(a, b))
    {
        return Some(forward);
    }
    active
        .into_iter()
        .max_by(|a, b| compare_market_priority(a, b))
}

/// Selects the first non-expired FOMC meeting from the implied Fed path.
#[must_use]
fn select_diagnostic_fed_meeting(
    fed_path: &[ImpliedFedMeetingPath],
    as_of_date: Option<NaiveDate>,
) -> Option<&ImpliedFedMeetingPath> {
    fed_path
        .iter()
        .find(|f| as_of_date.is_none_or(|today| !is_fomc_meeting_past(&f.meeting, today)))
}

/// Formats the plain-English policy & rates supporting metrics from FRED series.
#[must_use]
fn format_diagnostic_rates_summary(fred: &[FredSeriesSummary]) -> String {
    let find = |id: &str| {
        fred.iter()
            .find(|s| s.series_id == id && s.latest_value.is_finite())
    };
    join_present(&[
        find("DFII10").map(|s| format!("10Y real {:.2}%", s.latest_value)),
        find("T10Y2Y").map(|s| format!("2s10s {}%", fmt_signed_f64_commas(s.latest_value, 2))),
        find("T10Y3M").map(|s| format!("3m10s {}%", fmt_signed_f64_commas(s.latest_value, 2))),
        find("T5YIFR").map(|s| format!("5y5y infl {:.2}%", s.latest_value)),
    ])
}

/// Formats the plain-English credit & plumbing supporting metrics from FRED series.
#[must_use]
fn format_diagnostic_credit_summary(fred: &[FredSeriesSummary]) -> String {
    let find = |id: &str| {
        fred.iter()
            .find(|s| s.series_id == id && s.latest_value.is_finite())
    };
    join_present(&[
        find("BAMLH0A0HYM2").map(|s| format!("HY OAS {:.2}%", s.latest_value)),
        find("NFCI").map(|s| format!("NFCI {}", fmt_signed_f64(s.latest_value, 2))),
        find("DERIVED_SOFR_IORB_BPS")
            .map(|s| format!("SOFR-IORB {} bps", fmt_signed_f64_commas(s.latest_value, 1))),
        find("DERIVED_NET_LIQUIDITY").map(|s| {
            let base = format!("Net liq {} bn", fmt_f64_commas(s.latest_value, 1));
            match s.change_4w.filter(|v| v.is_finite()) {
                Some(chg) => format!("{base} (4w {})", fmt_signed_f64_commas(chg, 1)),
                None => base,
            }
        }),
    ])
}

/// Formats the plain-English labor supporting metrics from a [`SahmLaborDecomposition`].
#[must_use]
fn format_diagnostic_labor_summary(labor: &SahmLaborDecomposition) -> String {
    join_present(&[
        labor
            .sahm_realtime_pp
            .filter(|v| v.is_finite())
            .map(|v| format!("Sahm {} pp", fmt_signed_f64(v, 2))),
        labor.icsa_latest.filter(|v| v.is_finite()).map(|v| {
            let pctl = labor
                .icsa_pctl_52w
                .filter(|p| p.is_finite())
                .map_or_else(String::new, |p| format!(" ({})", fmt_pctl_short(p)));
            format!("ICSA {}{pctl}", fmt_i64(round_f64_i64(v)))
        }),
        labor.ccsa_latest.filter(|v| v.is_finite()).map(|v| {
            let pctl = labor
                .ccsa_pctl_52w
                .filter(|p| p.is_finite())
                .map_or_else(String::new, |p| format!(" ({})", fmt_pctl_short(p)));
            format!("CCSA {}{pctl}", fmt_i64(round_f64_i64(v)))
        }),
    ])
}

/// Computes deterministic Sahm labor decomposition, 4-stage causal transmission chain,
/// COT basis-trade confounders, and stale/expired prediction-market flags.
#[must_use]
#[expect(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "legacy macro diagnostics builder predating complexity ratchet"
)]
pub fn compute_macro_diagnostics(
    fred: &[FredSeriesSummary],
    cot: &[CftcCotStats],
    fed_path: &[ImpliedFedMeetingPath],
    markets: &[CrossVenueMacroMarket],
    curve_states: &[YieldCurveState],
    as_of_date: Option<NaiveDate>,
) -> MacroDiagnostics {
    let find = |id: &str| fred.iter().find(|s| s.series_id == id);

    // 1. Claudia Sahm Gate 1: Labor Supply vs. Demand Decomposition
    let sahm = find("SAHMREALTIME");
    let icsa = find("ICSA");
    let ccsa = find("CCSA");

    let sahm_val = sahm.map(|s| s.latest_value).filter(|v| v.is_finite());
    let icsa_val = icsa.map(|s| s.latest_value).filter(|v| v.is_finite());
    let ccsa_val = ccsa.map(|s| s.latest_value).filter(|v| v.is_finite());

    let (labor_status, confounder) = match (sahm_val, icsa_val, ccsa_val) {
        (None, None, None) => (SahmLaborStatus::Unavailable, None),
        (Some(sv), icsa_opt, _) if sv >= 0.50 => match icsa_opt {
            Some(iv) if iv >= 275_000.0 => (SahmLaborStatus::SahmActiveLayoffConfirmed, None),
            Some(iv) => (
                SahmLaborStatus::SahmActiveUnconfirmedByLayoffs,
                Some(format!(
                    "Sahm Rule active ({sv:.2} pp >= 0.50) without layoff confirmation (ICSA {:.0}k < 275k); test labor-supply/re-entrant expansion vs. demand destruction",
                    iv / 1000.0
                )),
            ),
            None => (
                SahmLaborStatus::SahmActiveUnconfirmedByLayoffs,
                Some(format!(
                    "Sahm Rule active ({sv:.2} pp >= 0.50) but ICSA is unavailable to confirm layoff-driven demand destruction"
                )),
            ),
        },
        (_, Some(iv), Some(cv))
            if (iv < 225_000.0
                || icsa
                    .and_then(|s| s.percentile_52w)
                    .is_some_and(|p| p <= 35.0))
                && (cv >= 1_900_000.0
                    || ccsa
                        .and_then(|s| s.percentile_52w)
                        .is_some_and(|p| p >= 75.0)) =>
        {
            (SahmLaborStatus::LowHireLowFireFreeze, None)
        }
        (Some(sv), _, _) if sv >= 0.30 => (SahmLaborStatus::CoolingWatch, None),
        (_, Some(iv), _) if iv >= 225_000.0 => (SahmLaborStatus::CoolingWatch, None),
        (_, _, Some(cv)) if cv >= 1_800_000.0 => (SahmLaborStatus::CoolingWatch, None),
        _ => (SahmLaborStatus::BenignExpansion, None),
    };

    let labor_decomposition = SahmLaborDecomposition {
        status: labor_status,
        sahm_realtime_pp: sahm_val,
        icsa_latest: icsa_val,
        icsa_change_4w: icsa.and_then(|s| s.change_4w),
        icsa_pctl_52w: icsa.and_then(|s| s.percentile_52w),
        ccsa_latest: ccsa_val,
        ccsa_change_4w: ccsa.and_then(|s| s.change_4w),
        ccsa_pctl_52w: ccsa.and_then(|s| s.percentile_52w),
        mechanical_rule_confounder: confounder,
    };

    // 2. Claudia Sahm Gate 2: 4-Stage Causal Transmission Chain
    let t10y2y = find("T10Y2Y");
    let t10y3m = find("T10Y3M");
    let dfii10 = find("DFII10");
    let t5yifr = find("T5YIFR");
    let mut rates_used = Vec::new();
    for s in [t10y2y, t10y3m, dfii10, t5yifr].into_iter().flatten() {
        rates_used.push(s.series_id.clone());
    }
    let any_inverted = curve_states.iter().any(|c| c.inverted)
        || t10y2y.is_some_and(|s| s.latest_value.is_finite() && s.latest_value < 0.0)
        || t10y3m.is_some_and(|s| s.latest_value.is_finite() && s.latest_value < 0.0);
    let real_restrictive =
        dfii10.is_some_and(|s| s.latest_value.is_finite() && s.latest_value > 2.0);
    let rates_state = if rates_used.is_empty() {
        TransmissionStageState::Unavailable
    } else if any_inverted && real_restrictive {
        TransmissionStageState::InvertedAndRestrictive
    } else if any_inverted {
        TransmissionStageState::Inverted
    } else if real_restrictive {
        TransmissionStageState::Restrictive
    } else {
        TransmissionStageState::Neutral
    };
    let rates_summary = format_diagnostic_rates_summary(fred);
    let policy_and_rates = TransmissionLink {
        state: rates_state,
        summary: if rates_summary.is_empty() {
            "FRED rate/curve series unavailable".to_string()
        } else {
            rates_summary
        },
        series_used: rates_used,
    };

    let hy = find("BAMLH0A0HYM2");
    let nfci = find("NFCI");
    let sofr_iorb = find("DERIVED_SOFR_IORB_BPS");
    let net_liq = find("DERIVED_NET_LIQUIDITY");
    let mut credit_used = Vec::new();
    for s in [hy, nfci, sofr_iorb, net_liq].into_iter().flatten() {
        credit_used.push(s.series_id.clone());
    }
    let credit_stressed = hy.is_some_and(|s| s.latest_value.is_finite() && s.latest_value > 5.0)
        || nfci.is_some_and(|s| s.latest_value.is_finite() && s.latest_value > 0.50);
    let credit_tightening = hy.is_some_and(|s| s.latest_value.is_finite() && s.latest_value >= 3.5)
        || nfci.is_some_and(|s| s.latest_value.is_finite() && s.latest_value > 0.0)
        || sofr_iorb.is_some_and(|s| s.latest_value.is_finite() && s.latest_value >= 10.0)
        || net_liq
            .and_then(|s| s.change_4w)
            .is_some_and(|d| d.is_finite() && d <= -150.0);
    let credit_state = if credit_used.is_empty() {
        TransmissionStageState::Unavailable
    } else if credit_stressed {
        TransmissionStageState::Stressed
    } else if credit_tightening {
        TransmissionStageState::Tightening
    } else {
        TransmissionStageState::Benign
    };
    let credit_summary = format_diagnostic_credit_summary(fred);
    let credit_and_plumbing = TransmissionLink {
        state: credit_state,
        summary: if credit_summary.is_empty() {
            "FRED credit/plumbing series unavailable".to_string()
        } else {
            credit_summary
        },
        series_used: credit_used,
    };

    let mut labor_used = Vec::new();
    for s in [sahm, icsa, ccsa].into_iter().flatten() {
        labor_used.push(s.series_id.clone());
    }
    let labor_link_state = match labor_status {
        SahmLaborStatus::Unavailable => TransmissionStageState::Unavailable,
        SahmLaborStatus::SahmActiveLayoffConfirmed => TransmissionStageState::Stressed,
        SahmLaborStatus::SahmActiveUnconfirmedByLayoffs
        | SahmLaborStatus::LowHireLowFireFreeze
        | SahmLaborStatus::CoolingWatch => TransmissionStageState::Cooling,
        SahmLaborStatus::BenignExpansion => TransmissionStageState::Benign,
    };
    let labor_summary = format_diagnostic_labor_summary(&labor_decomposition);
    let labor_demand = TransmissionLink {
        state: labor_link_state,
        summary: if labor_summary.is_empty() {
            "FRED labor series unavailable".to_string()
        } else {
            labor_summary
        },
        series_used: labor_used,
    };

    let rec_odds = select_diagnostic_recession_market(markets, as_of_date);
    let mut mkt_parts = Vec::new();
    if let Some(rm) = rec_odds {
        mkt_parts.push(format!(
            "Recession odds {:.1}% (\"{}\")",
            rm.consensus_prob_pct,
            sanitize_market_title(&rm.title)
        ));
    }
    if let Some(next_fomc) = select_diagnostic_fed_meeting(fed_path, as_of_date) {
        mkt_parts.push(format!(
            "Next FOMC {}: Cut {:.0}% / Hold {:.0}% / Hike {:.0}%",
            next_fomc.meeting,
            next_fomc.cut_prob_pct,
            next_fomc.hold_prob_pct,
            next_fomc.hike_prob_pct
        ));
    }
    let mkt_state = if mkt_parts.is_empty() || labor_status == SahmLaborStatus::Unavailable {
        TransmissionStageState::Unavailable
    } else if let Some(rm) = rec_odds {
        let hard_recession = labor_status == SahmLaborStatus::SahmActiveLayoffConfirmed;
        let hard_calm = matches!(
            labor_status,
            SahmLaborStatus::BenignExpansion | SahmLaborStatus::SahmActiveUnconfirmedByLayoffs
        );
        if (rm.consensus_prob_pct >= RECESSION_ODDS_HIGH_CALM_PCT && hard_calm)
            || (rm.consensus_prob_pct <= RECESSION_ODDS_LOW_CONFIRMED_PCT && hard_recession)
            || (sahm_val.is_some_and(|v| v >= 0.50)
                && rm.consensus_prob_pct <= RECESSION_ODDS_LOW_SAHM_PCT)
        {
            TransmissionStageState::Divergent
        } else {
            TransmissionStageState::Aligned
        }
    } else {
        TransmissionStageState::Unavailable
    };
    let mkt_summary = if mkt_parts.is_empty() {
        MARKET_PRICING_UNAVAILABLE_SUMMARY.to_string()
    } else if labor_status == SahmLaborStatus::Unavailable {
        format!("{} · hard labor data unavailable", mkt_parts.join(" · "))
    } else if rec_odds.is_none() {
        format!("{} · no active recession contract", mkt_parts.join(" · "))
    } else {
        mkt_parts.join(" · ")
    };
    let market_pricing_vs_data = TransmissionLink {
        state: mkt_state,
        summary: mkt_summary,
        series_used: Vec::new(),
    };

    // 3. Structural CFTC COT confounders (UST 10Y / 2Y cash-futures basis trade)
    let mut cot_structural_caveats = Vec::new();
    for c in cot {
        if matches!(c.contract_code.as_str(), "043602" | "042601")
            && c.status == MetricStatus::Ok
            && let Some(div) = c.fast_vs_slow_divergence_pp
            && div.abs() >= COT_SPLIT_MIN_DIV_PP
        {
            cot_structural_caveats.push(format!(
                "{} ({}) fast/slow split ({div:+.1} pp) is structurally confounded by Treasury cash-futures basis trades; discount unless corroborated by funding/yield moves",
                c.market_name, c.contract_code
            ));
        }
    }

    // 4. Expired or stale prediction-market contracts relative to as_of_date
    let mut expired_or_stale_contracts = Vec::new();
    if let Some(today) = as_of_date {
        for m in markets {
            if let Some(end_dt) = parse_iso_date_prefix(m.end_date.as_deref())
                && end_dt < today
            {
                expired_or_stale_contracts.push(format!(
                    "expired cross-venue contract '{}' (end_date {end_dt} < as_of {today})",
                    m.title
                ));
            }
        }
        for f in fed_path {
            if is_fomc_meeting_past(&f.meeting, today) {
                expired_or_stale_contracts.push(format!(
                    "expired implied_fed_path meeting '{}' (before {})",
                    f.meeting, today
                ));
            }
        }
    }

    MacroDiagnostics {
        labor_decomposition,
        transmission_chain: MacroTransmissionChain {
            policy_and_rates,
            credit_and_plumbing,
            labor_demand,
            market_pricing_vs_data,
        },
        cot_structural_caveats,
        expired_or_stale_contracts,
    }
}

#[cfg(test)]
mod tests {
    use super::{SCHEDULED_FOMC, fomc_decision_date_for_month};
    use chrono::{Datelike, Utc};

    #[test]
    fn fomc_schedule_covers_the_current_year() {
        // Calendar-freshness guard: when this fails, SCHEDULED_FOMC has expired
        // or thinned out. Extend it from federalreserve.gov and update the
        // estimated-schedule fallback anchor in next_fomc_decision_date.
        let year = Utc::now().year();
        let meetings: Vec<u32> = SCHEDULED_FOMC
            .iter()
            .filter(|&&(y, _, _)| y == year)
            .map(|&(_, m, _)| m)
            .collect();
        assert!(
            meetings.len() >= 6,
            "SCHEDULED_FOMC covers only {} meetings in {year}; extend the published schedule",
            meetings.len()
        );
        assert!(fomc_decision_date_for_month(year, meetings[0]).is_some());
    }

    #[test]
    fn level_bands_and_sahm_diagnostics_catch_supply_confounders_and_ust_basis_trades() {
        use super::{classify_fred_level_band, compute_macro_diagnostics};
        use crate::service::FredSeriesSummary;
        use crate::stats::{
            CftcCotStats, CrossVenueMacroMarket, ImpliedFedMeetingPath, MetricStatus,
            YieldCurveState,
        };
        use chrono::NaiveDate;

        assert_eq!(classify_fred_level_band("NFCI", -0.35), Some("loose"));
        assert_eq!(
            classify_fred_level_band("BAMLH0A0HYM2", 3.40),
            Some("tight")
        );
        assert_eq!(
            classify_fred_level_band("SAHMREALTIME", 0.53),
            Some("recession_trigger_active")
        );
        assert_eq!(
            classify_fred_level_band("DERIVED_VIX_VIX3M_RATIO", 1.05),
            Some("backwardation")
        );

        let mk_fred =
            |id: &str, val: f64, chg4w: Option<f64>, pctl: Option<f64>| FredSeriesSummary {
                series_id: id.into(),
                label: id.into(),
                category: "Test".into(),
                unit: "%".into(),
                observation_date: "2026-12-01".into(),
                latest_value: val,
                change_4w: chg4w,
                change_13w: None,
                percentile_52w: pctl,
                level_band: classify_fred_level_band(id, val).map(str::to_string),
                ..Default::default()
            };
        let fred = vec![
            mk_fred("SAHMREALTIME", 0.53, Some(0.10), Some(96.0)),
            mk_fred("ICSA", 212_000.0, Some(-4_000.0), Some(28.0)),
            mk_fred("CCSA", 1_850_000.0, Some(20_000.0), Some(62.0)),
            mk_fred("T10Y2Y", -0.25, Some(-0.10), Some(15.0)),
            mk_fred("DFII10", 2.15, Some(0.08), Some(88.0)),
            mk_fred("BAMLH0A0HYM2", 3.20, Some(0.05), Some(30.0)),
            mk_fred("NFCI", -0.30, Some(0.02), Some(85.0)),
        ];
        let curves = vec![YieldCurveState {
            curve: "2s10s".into(),
            series_id: "T10Y2Y".into(),
            latest_spread_pct: -0.25,
            change_4w_pp: Some(-0.10),
            inverted: true,
            regime: "bear_flattening".into(),
            regime_label: "Bear flattening".into(),
        }];
        let cot = vec![CftcCotStats {
            status: MetricStatus::Ok,
            reason: None,
            as_of: Some("2026-12-01".into()),
            contract_code: "043602".into(),
            market_name: "UST 10Y NOTE".into(),
            open_interest_contracts: Some(5_000_000.0),
            noncomm_long_contracts: None,
            noncomm_short_contracts: None,
            noncomm_net_contracts: Some(-600_000.0),
            noncomm_net_pct_oi: Some(-12.0),
            noncomm_net_4w_change_contracts: None,
            percentile_52w: Some(40.0),
            sample_weeks: 52,
            report_type: Some("tff".into()),
            fast_money_label: Some("Leveraged Money".into()),
            slow_money_label: Some("Asset Managers".into()),
            fast_money_net_contracts: Some(-1_200_000.0),
            fast_money_net_pct_oi: Some(-24.0),
            fast_money_percentile_52w: Some(15.0),
            slow_money_net_contracts: Some(900_000.0),
            slow_money_net_pct_oi: Some(18.0),
            slow_money_percentile_52w: Some(85.0),
            fast_vs_slow_divergence_pp: Some(-42.0),
            percentile_band: Some(crate::stats::PercentileBand::Neutral),
            fast_slow_divergence_elevated: true,
        }];
        let fed_path = vec![ImpliedFedMeetingPath {
            meeting: "2026-10".into(),
            cut_prob_pct: 50.0,
            hold_prob_pct: 50.0,
            hike_prob_pct: 0.0,
            contract_count: 2,
            venues: vec!["polymarket".into()],
            dominant_outcome: crate::stats::FedDominantOutcome::Cut,
        }];
        let markets = vec![CrossVenueMacroMarket {
            category: "Recession".into(),
            title: "US Recession in 2026?".into(),
            consensus_prob_pct: 18.0,
            spread_pp: Some(2.0),
            polymarket_prob_pct: Some(19.0),
            kalshi_prob_pct: Some(17.0),
            polymarket_volume_usd: Some(1_000_000.0),
            kalshi_notional_volume_usd: Some(1_000_000.0),
            total_volume_usd: None,
            end_date: Some("2026-12-31T23:59:59Z".into()),
            venues: vec!["polymarket".into(), "kalshi".into()],
            urls: vec![],
            is_wide_spread: false,
        }];

        let diag = compute_macro_diagnostics(
            &fred,
            &cot,
            &fed_path,
            &markets,
            &curves,
            NaiveDate::from_ymd_opt(2026, 12, 9),
        );
        assert_eq!(
            diag.labor_decomposition.status,
            super::SahmLaborStatus::SahmActiveUnconfirmedByLayoffs
        );
        assert!(
            diag.labor_decomposition
                .mechanical_rule_confounder
                .as_deref()
                .is_some_and(|s| s.contains("without layoff confirmation"))
        );
        assert_eq!(
            diag.transmission_chain.policy_and_rates.state,
            super::TransmissionStageState::InvertedAndRestrictive
        );
        assert_eq!(
            diag.transmission_chain.credit_and_plumbing.state,
            super::TransmissionStageState::Benign
        );
        assert_eq!(
            diag.transmission_chain.market_pricing_vs_data.state,
            super::TransmissionStageState::Divergent
        );
        assert_eq!(diag.cot_structural_caveats.len(), 1);
        assert!(diag.cot_structural_caveats[0].contains("cash-futures basis"));
        assert_eq!(diag.expired_or_stale_contracts.len(), 1);
    }

    #[test]
    fn macro_diagnostics_flags_mon_yyyy_and_same_month_post_decision_fomc_meetings() {
        use super::{ImpliedFedMeetingPath, compute_macro_diagnostics};
        use chrono::NaiveDate;

        let mk_meeting = |meeting: &str| ImpliedFedMeetingPath {
            meeting: meeting.to_string(),
            cut_prob_pct: 10.0,
            hold_prob_pct: 90.0,
            hike_prob_pct: 0.0,
            contract_count: 2,
            venues: vec!["polymarket".into()],
            dominant_outcome: crate::stats::FedDominantOutcome::Hold,
        };
        let fed_path = vec![mk_meeting("Jun 2025"), mk_meeting("Dec 2026")];

        // On 2026-12-08 (day before Dec 9, 2026 FOMC), only Jun 2025 is expired.
        let before_dec = compute_macro_diagnostics(
            &[],
            &[],
            &fed_path,
            &[],
            &[],
            NaiveDate::from_ymd_opt(2026, 12, 8),
        );
        assert_eq!(before_dec.expired_or_stale_contracts.len(), 1);
        assert!(before_dec.expired_or_stale_contracts[0].contains("Jun 2025"));

        // On 2026-12-18 (after Dec 9, 2026 FOMC), both Jun 2025 and Dec 2026 are expired.
        let after_dec = compute_macro_diagnostics(
            &[],
            &[],
            &fed_path,
            &[],
            &[],
            NaiveDate::from_ymd_opt(2026, 12, 18),
        );
        assert_eq!(after_dec.expired_or_stale_contracts.len(), 2);
        assert!(
            after_dec
                .expired_or_stale_contracts
                .iter()
                .any(|s| s.contains("Dec 2026"))
        );
    }

    #[test]
    fn market_pricing_prefers_forward_recession_contract_over_near_settled_and_skips_expired() {
        use super::compute_macro_diagnostics;
        use crate::service::FredSeriesSummary;
        use crate::stats::{CrossVenueMacroMarket, ImpliedFedMeetingPath};
        use chrono::NaiveDate;

        let mk_fred = |id: &str, val: f64| FredSeriesSummary {
            series_id: id.into(),
            label: id.into(),
            category: "Labor".into(),
            unit: "persons".into(),
            observation_date: "2026-12-10".into(),
            latest_value: val,
            ..Default::default()
        };
        let fred = vec![
            mk_fred("SAHMREALTIME", -0.03),
            mk_fred("ICSA", 193_000.0),
            mk_fred("CCSA", 1_661_000.0),
        ];
        let fed_path = vec![
            ImpliedFedMeetingPath {
                meeting: "Dec 2026".into(),
                cut_prob_pct: 5.0,
                hold_prob_pct: 95.0,
                hike_prob_pct: 0.0,
                contract_count: 1,
                venues: vec!["polymarket".into()],
                dominant_outcome: crate::stats::FedDominantOutcome::Hold,
            },
            ImpliedFedMeetingPath {
                meeting: "Jan 2027".into(),
                cut_prob_pct: 10.0,
                hold_prob_pct: 23.5,
                hike_prob_pct: 66.5,
                contract_count: 1,
                venues: vec!["polymarket".into()],
                dominant_outcome: crate::stats::FedDominantOutcome::Hike,
            },
        ];
        let markets = vec![
            CrossVenueMacroMarket {
                category: "Recession".into(),
                title: "Expired 2025 recession?".into(),
                consensus_prob_pct: 99.0,
                spread_pp: None,
                polymarket_prob_pct: Some(99.0),
                kalshi_prob_pct: None,
                polymarket_volume_usd: Some(50_000_000.0),
                kalshi_notional_volume_usd: None,
                total_volume_usd: Some(50_000_000.0),
                end_date: Some("2026-01-31".into()),
                venues: vec!["polymarket".into()],
                urls: vec![],
                is_wide_spread: false,
            },
            CrossVenueMacroMarket {
                category: "Recession".into(),
                title: "US recession by end of 2026?".into(),
                consensus_prob_pct: 1.69,
                spread_pp: Some(0.55),
                polymarket_prob_pct: Some(2.1),
                kalshi_prob_pct: Some(1.5),
                polymarket_volume_usd: Some(3_000_000.0),
                kalshi_notional_volume_usd: Some(2_000_000.0),
                total_volume_usd: None,
                end_date: Some("2027-01-31".into()),
                venues: vec!["polymarket".into(), "kalshi".into()],
                urls: vec![],
                is_wide_spread: false,
            },
            CrossVenueMacroMarket {
                category: "Recession".into(),
                title: "Will there be a recession in 2027? (Yes)".into(),
                consensus_prob_pct: 30.5,
                spread_pp: None,
                polymarket_prob_pct: None,
                kalshi_prob_pct: Some(30.5),
                polymarket_volume_usd: None,
                kalshi_notional_volume_usd: Some(200_000.0),
                total_volume_usd: Some(200_000.0),
                end_date: Some("2028-01-31".into()),
                venues: vec!["kalshi".into()],
                urls: vec![],
                is_wide_spread: false,
            },
        ];

        let diag = compute_macro_diagnostics(
            &fred,
            &[],
            &fed_path,
            &markets,
            &[],
            NaiveDate::from_ymd_opt(2026, 12, 11),
        );
        let summary = &diag.transmission_chain.market_pricing_vs_data.summary;
        assert!(
            summary.contains("30.5%") && summary.contains("recession in 2027"),
            "expected forward 2027 recession contract over near-settled 2026/expired 2025: {summary}"
        );
        assert!(
            !summary.contains("1.69%") && !summary.contains("99.0%"),
            "near-settled and expired contracts should not be selected: {summary}"
        );
        assert!(
            summary.contains("Next FOMC Jan 2027"),
            "expired Dec 2026 meeting should be skipped: {summary}"
        );
        assert_eq!(
            diag.transmission_chain.market_pricing_vs_data.state,
            super::TransmissionStageState::Aligned
        );
    }

    #[test]
    fn market_pricing_is_unavailable_without_hard_labor_data_or_recession_contract() {
        use super::compute_macro_diagnostics;
        use crate::service::FredSeriesSummary;
        use crate::stats::{CrossVenueMacroMarket, ImpliedFedMeetingPath};
        use chrono::NaiveDate;

        let today = NaiveDate::from_ymd_opt(2026, 12, 11);
        let markets = vec![CrossVenueMacroMarket {
            category: "Recession".into(),
            title: "Will there be a recession in 2027? (Yes)".into(),
            consensus_prob_pct: 30.5,
            spread_pp: None,
            polymarket_prob_pct: None,
            kalshi_prob_pct: Some(30.5),
            polymarket_volume_usd: None,
            kalshi_notional_volume_usd: Some(200_000.0),
            total_volume_usd: Some(200_000.0),
            end_date: Some("2028-01-31".into()),
            venues: vec!["kalshi".into()],
            urls: vec![],
            is_wide_spread: false,
        }];
        let no_labor = compute_macro_diagnostics(&[], &[], &[], &markets, &[], today);
        assert_eq!(
            no_labor.labor_decomposition.status,
            super::SahmLaborStatus::Unavailable
        );
        assert_eq!(
            no_labor.transmission_chain.market_pricing_vs_data.state,
            super::TransmissionStageState::Unavailable
        );
        assert!(
            no_labor
                .transmission_chain
                .market_pricing_vs_data
                .summary
                .contains("hard labor data unavailable"),
            "unexpected summary: {}",
            no_labor.transmission_chain.market_pricing_vs_data.summary
        );

        let fred_labor = vec![FredSeriesSummary {
            series_id: "ICSA".into(),
            label: "ICSA".into(),
            category: "Labor".into(),
            unit: "persons".into(),
            observation_date: "2026-12-10".into(),
            latest_value: 193_000.0,
            ..Default::default()
        }];
        let fed_only = vec![ImpliedFedMeetingPath {
            meeting: "Jan 2027".into(),
            cut_prob_pct: 10.0,
            hold_prob_pct: 80.0,
            hike_prob_pct: 10.0,
            contract_count: 1,
            venues: vec!["polymarket".into()],
            dominant_outcome: crate::stats::FedDominantOutcome::Hold,
        }];
        let no_recession_market =
            compute_macro_diagnostics(&fred_labor, &[], &fed_only, &[], &[], today);
        assert_eq!(
            no_recession_market
                .transmission_chain
                .market_pricing_vs_data
                .state,
            super::TransmissionStageState::Unavailable
        );
        assert!(
            no_recession_market
                .transmission_chain
                .market_pricing_vs_data
                .summary
                .contains("no active recession contract"),
            "unexpected summary: {}",
            no_recession_market
                .transmission_chain
                .market_pricing_vs_data
                .summary
        );
    }

    #[test]
    fn recession_selection_prefers_dated_forward_contract_over_undated_and_falls_back_when_only_undated()
     {
        use super::select_diagnostic_recession_market;
        use crate::stats::CrossVenueMacroMarket;
        use chrono::NaiveDate;

        let today = NaiveDate::from_ymd_opt(2026, 12, 11);
        let undated = CrossVenueMacroMarket {
            category: "Recession".into(),
            title: "Undated recession?".into(),
            consensus_prob_pct: 40.0,
            spread_pp: None,
            polymarket_prob_pct: Some(40.0),
            kalshi_prob_pct: None,
            polymarket_volume_usd: Some(5_000_000.0),
            kalshi_notional_volume_usd: None,
            total_volume_usd: Some(5_000_000.0),
            end_date: None,
            venues: vec!["polymarket".into()],
            urls: vec![],
            is_wide_spread: false,
        };
        let dated_forward = CrossVenueMacroMarket {
            category: "Recession".into(),
            title: "Will there be a recession in 2027?".into(),
            consensus_prob_pct: 30.5,
            spread_pp: None,
            polymarket_prob_pct: None,
            kalshi_prob_pct: Some(30.5),
            polymarket_volume_usd: None,
            kalshi_notional_volume_usd: Some(200_000.0),
            total_volume_usd: Some(200_000.0),
            end_date: Some("2028-01-31".into()),
            venues: vec!["kalshi".into()],
            urls: vec![],
            is_wide_spread: false,
        };

        let mixed = vec![undated.clone(), dated_forward];
        let picked_mixed = select_diagnostic_recession_market(&mixed, today)
            .expect("expected a selected recession market");
        assert_eq!(picked_mixed.title, "Will there be a recession in 2027?");

        let only_undated = vec![undated];
        let picked_fallback = select_diagnostic_recession_market(&only_undated, today)
            .expect("expected fallback to undated recession market");
        assert_eq!(picked_fallback.title, "Undated recession?");
    }

    #[test]
    fn conflicting_macro_transmission_signals_and_apply_conflict_cap() {
        use super::{
            CONFLICTING_MACRO_TRANSMISSION_SIGNALS, MacroTransmissionChain, SahmLaborStatus,
            TransmissionLink, TransmissionStageState, has_conflicting_macro_transmission_signals,
        };
        let mk_link = |state| TransmissionLink {
            state,
            summary: String::new(),
            series_used: Vec::new(),
        };
        let chain = MacroTransmissionChain {
            policy_and_rates: mk_link(TransmissionStageState::Inverted),
            credit_and_plumbing: mk_link(TransmissionStageState::Neutral),
            labor_demand: mk_link(TransmissionStageState::Benign),
            market_pricing_vs_data: mk_link(TransmissionStageState::Aligned),
        };
        assert!(has_conflicting_macro_transmission_signals(
            SahmLaborStatus::BenignExpansion,
            Some(&chain),
            &[]
        ));
        assert!(has_conflicting_macro_transmission_signals(
            SahmLaborStatus::SahmActiveLayoffConfirmed,
            None,
            &["Narrative vs. labor: disconnect".to_string()]
        ));
        assert!(!has_conflicting_macro_transmission_signals(
            SahmLaborStatus::SahmActiveLayoffConfirmed,
            Some(&MacroTransmissionChain {
                policy_and_rates: mk_link(TransmissionStageState::Inverted),
                credit_and_plumbing: mk_link(TransmissionStageState::Neutral),
                labor_demand: mk_link(TransmissionStageState::Cooling),
                market_pricing_vs_data: mk_link(TransmissionStageState::Aligned),
            }),
            &[]
        ));

        let mut comp = crate::service::MacroDataCompleteness {
            confidence_cap: crate::stats::ConfidenceCap::High,
            ..Default::default()
        };
        comp.apply_conflict_cap(true);
        comp.apply_conflict_cap(true);
        assert_eq!(comp.confidence_cap, crate::stats::ConfidenceCap::Moderate);
        assert_eq!(
            comp.cap_reasons
                .iter()
                .filter(|r| r.as_str() == CONFLICTING_MACRO_TRANSMISSION_SIGNALS)
                .count(),
            1
        );

        let mut low_comp = crate::service::MacroDataCompleteness {
            confidence_cap: crate::stats::ConfidenceCap::Low,
            ..Default::default()
        };
        low_comp.apply_conflict_cap(true);
        assert_eq!(low_comp.confidence_cap, crate::stats::ConfidenceCap::Low);
    }
}
