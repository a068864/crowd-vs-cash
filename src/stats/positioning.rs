use std::collections::{BTreeMap, HashSet};

use chrono::{Datelike, NaiveDate};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::db::repo::{
    CftcCotRecord, DailyMetricRow, Form4TxClass, InsiderSyncMetaRecord, InsiderTxRecord,
    SecAcuteEventKind, SecAcuteEventRecord,
};

use super::{
    CFTC_MIN_SAMPLE_WEEKS, COT_SPLIT_MIN_DIV_PP, CompactTable, FINRA_MIN_SAMPLE_DAYS,
    InsiderRegime, MetricStatus, PercentileBand, SignalTone, classify_percentile_band,
    empirical_percentile, mean, median, rolling_dated_means, round2,
};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "90-day FINRA Reg SHO consolidated off-exchange daily short-sale volume summary with 20-day sample guard."
)]
pub struct FinraShortStats {
    #[schemars(
        description = "Hygiene status: ok, thin (<20 trading days or a gapped latest 10-trading-day window), or missing (no FINRA rows)."
    )]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest ISO trade date (YYYY-MM-DD) reported by FINRA Reg SHO.")]
    pub as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Trailing 10-trading-day mean daily short-sale volume share of total volume (0..100%)."
    )]
    pub avg_10d_short_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "90-day empirical median daily short-sale volume share of total volume (0..100%)."
    )]
    pub median_90d_short_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Latest single trading day short-sale volume share (latest_short_vol_shares / latest_total_vol_shares * 100, 0..100%)."
    )]
    pub latest_short_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Divergence between latest single-day short % and trailing 10-day average short % (percentage points)."
    )]
    pub latest_vs_10d_avg_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Latest trading day consolidated off-exchange short volume (shares)."
    )]
    pub latest_short_vol_shares: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Latest trading day consolidated off-exchange total volume (shares)."
    )]
    pub latest_total_vol_shares: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Empirical 90-day mid-rank percentile (0..100 scale) of trailing 10-day average short %; null when sample_days < 20."
    )]
    pub percentile_90d: Option<f64>,
    #[schemars(description = "Number of FINRA Reg SHO trading days in the 90-day window.")]
    pub sample_days: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "90-day empirical percentile band of trailing 10-day short volume share."
    )]
    pub percentile_band: Option<PercentileBand>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Corporate governance role tier for Form 4 insider conviction weighting.")]
pub(super) enum InsiderRoleTier {
    CSuite,
    Officer,
    Director,
    TenPctOwner,
    #[default]
    Other,
}

impl InsiderRoleTier {
    #[must_use]
    pub(super) const fn weight(self) -> f64 {
        match self {
            Self::CSuite => 3.0,
            Self::Officer => 2.0,
            Self::Director => 1.0,
            Self::TenPctOwner | Self::Other => 0.5,
        }
    }
}

fn has_word_phrase(hay: &str, phrase: &str) -> bool {
    hay.match_indices(phrase).any(|(start, _)| {
        let end = start + phrase.len();
        let left_ok = start == 0
            || !hay[..start]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric);
        let right_ok =
            end == hay.len() || !hay[end..].chars().next().is_some_and(char::is_alphanumeric);
        left_ok && right_ok
    })
}

#[must_use]
pub(super) fn classify_insider_role(
    is_officer: bool,
    is_corporate_insider: bool,
    is_ten_pct_owner: bool,
    title: &str,
) -> InsiderRoleTier {
    let low = title.trim().to_ascii_lowercase().replace('-', " ");
    let is_vp = has_word_phrase(&low, "vice president")
        || has_word_phrase(&low, "vp")
        || has_word_phrase(&low, "svp")
        || has_word_phrase(&low, "evp");
    let is_c_suite = [
        "chief executive",
        "ceo",
        "chief financial",
        "cfo",
        "chief operating",
        "coo",
        "general counsel",
        "chief legal",
        "chief accounting",
        "chief investment",
        "chairman",
    ]
    .iter()
    .any(|tok| has_word_phrase(&low, tok))
        || (has_word_phrase(&low, "president")
            && (!is_vp || has_word_phrase(&low, "president and") || low.contains("president &")));

    if is_c_suite {
        InsiderRoleTier::CSuite
    } else if is_officer
        || is_vp
        || ["officer", "treasurer", "controller", "secretary", "head of"]
            .iter()
            .any(|tok| has_word_phrase(&low, tok))
    {
        InsiderRoleTier::Officer
    } else if is_corporate_insider {
        InsiderRoleTier::Director
    } else if is_ten_pct_owner {
        InsiderRoleTier::TenPctOwner
    } else {
        InsiderRoleTier::Other
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Rolling 30-calendar-day discretionary open-market insider cluster buying summary."
)]
pub struct DiscretionaryClusterBuy30d {
    #[schemars(
        description = "Count of distinct corporate insiders executing DiscretionaryOpenMarketBuy within the 30-day window."
    )]
    pub distinct_insiders: usize,
    #[schemars(description = "Count of distinct C-suite insiders in the 30-day buy window.")]
    pub c_suite_insiders: usize,
    #[schemars(
        description = "Count of distinct non-C-suite officer insiders in the 30-day buy window."
    )]
    pub officer_insiders: usize,
    #[schemars(
        description = "Number of discretionary open-market buy transactions in the 30-day window."
    )]
    pub tx_count: usize,
    #[schemars(
        description = "Aggregate dollar value of discretionary buys in the 30-day window (USD)."
    )]
    pub total_usd: f64,
    #[schemars(
        description = "Role-weighted dollar value (C-suite 3x, officer 2x, director 1x) in the 30-day window (USD)."
    )]
    pub role_weighted_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Median post-trade ownership stake increase (%) across buys with valid pre-trade holdings."
    )]
    pub median_stake_increase_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "ISO start date (YYYY-MM-DD) of the 30-day window.")]
    pub window_start: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "ISO end date (YYYY-MM-DD) of the 30-day window.")]
    pub window_end: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Pre-aggregated SEC Form 4 open-market transaction bucket over the 90-day window."
)]
pub struct InsiderBucket {
    #[schemars(description = "Number of open-market Form 4 transaction lines in this bucket.")]
    pub tx_count: usize,
    #[schemars(description = "Aggregate dollar value of transactions in this bucket (USD).")]
    pub total_usd: f64,
    #[schemars(description = "Number of distinct reporting insiders in this bucket.")]
    pub distinct_insiders: usize,
    #[schemars(
        description = "Number of non-overlapping 14-calendar-day clusters involving at least 2 distinct insiders in this bucket."
    )]
    pub cluster_count_14d: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Summary of outside 10%-owner-only open-market Form 4 transactions separated from corporate officer/director buckets."
)]
pub struct TenPctOwnerSummary {
    #[schemars(
        description = "Aggregate 90-day open-market purchases by non-officer/non-director 10% owners (USD)."
    )]
    pub buys_usd: f64,
    #[schemars(
        description = "Aggregate 90-day open-market sales by non-officer/non-director 10% owners (USD)."
    )]
    pub sells_usd: f64,
    #[schemars(
        description = "Count of distinct outside 10%-owner entities trading in the 90-day window."
    )]
    pub distinct_owners: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "90-day SEC EDGAR Form 4 issuer-verified open-market insider positioning pre-aggregated into corporate discretionary buys, 10b5-1 plan sales, other sales, and separated outside 10%-owner activity."
)]
pub struct InsiderStats {
    #[schemars(
        description = "Hygiene status: ok, thin (truncated by fetch cap), missing (unresolved CIK), or suspect (sales concentrated in thin post-IPO window)."
    )]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Human-readable explanation when status is not ok or when no open-market Form 4 trades occurred."
    )]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Latest ISO trade date (YYYY-MM-DD) among cached Form 4 open-market transactions, if any."
    )]
    pub as_of: Option<String>,
    #[schemars(
        description = "Net open-market purchases minus sales over the latest cached 30-calendar-day Form 4 window (USD)."
    )]
    pub net_30d_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Trade date (YYYY-MM-DD) the 30-day net window is anchored to; compare against the reference date to judge staleness."
    )]
    pub net_30d_window_end: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Accession number of the latest cached Form 4 filing.")]
    pub latest_accession_no: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Direct clickable SEC EDGAR Archives index URL for the latest Form 4 filing."
    )]
    pub latest_edgar_url: Option<String>,
    #[schemars(description = "Lookback window in calendar days (90).")]
    pub window_days: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Categorical hygiene flag ('issuer_cik_verified', 'fetch_cap_truncated', 'post_ipo_window')."
    )]
    pub confidence_flag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Count of Form 4 XML filings skipped because `<issuerCik>` did not match this issuer (e.g., holding-company portfolio trades)."
    )]
    pub skipped_non_issuer_filings: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "True if the Form 4 XML fetch cap was reached before exhausting the 90-day window."
    )]
    pub truncated_by_fetch_cap: Option<bool>,
    #[schemars(
        description = "Corporate officer/director discretionary open-market purchases (code P, is_10b5_1=false)."
    )]
    pub discretionary_buys: InsiderBucket,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Pre-scheduled 10b5-1 open-market purchases (code P, is_10b5_1=true); omitted when empty."
    )]
    pub plan_10b5_1_buys: Option<InsiderBucket>,
    #[schemars(
        description = "Corporate officer/director pre-scheduled Rule 10b5-1 plan open-market sales (code S, is_10b5_1=true)."
    )]
    pub plan_10b5_1_sells: InsiderBucket,
    #[schemars(
        description = "Corporate officer/director other (non-10b5-1 / discretionary) open-market sales (code S, is_10b5_1=false)."
    )]
    pub other_sells: InsiderBucket,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Aggregate USD footprint of option exercises (M), conversions (C), awards/gifts (A/G) and derivative (I) lines in the 90-day window — non-signal noise excluded from the buckets above; omitted when none."
    )]
    pub exercise_award_noise_90d_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Aggregate USD footprint of code-F tax-withholding lines (issuer-withheld shares, usually zero value); omitted when none."
    )]
    pub tax_withholding_noise_90d_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Portion of discretionary (non-10b5-1) corporate sale USD made within 30 days after that insider's own option exercise/conversion/award (M/C/A) — exercise-financing noise rather than conviction selling; omitted when none."
    )]
    pub exercise_financed_sells_90d_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Separated summary of outside 10%-owner-only open-market Form 4 trades (excluded from officer/director cluster flags); omitted when empty."
    )]
    pub ten_pct_owner_summary: Option<TenPctOwnerSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Compact table of up to 5 notable corporate Form 4 rows prioritizing discretionary buys, then distinct-insider non-10b5-1 sales, then largest 10b5-1 sales."
    )]
    pub notable_rows: Option<CompactTable>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Pre-classified semantic display tone for non-10b5-1 insider sales.")]
    pub other_sells_tone: Option<SignalTone>,
    #[serde(default)]
    #[schemars(description = "Discretionary insider activity regime classification.")]
    pub signal_regime: InsiderRegime,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Rolling 30-day discretionary open-market cluster buy summary (distinct insiders, USD, role-weighted USD, median stake % increase)."
    )]
    pub discretionary_cluster_buy_30d: Option<DiscretionaryClusterBuy30d>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Role-weighted 90-day discretionary open-market buy value (C-suite 3x, officer 2x, director 1x)."
    )]
    pub discretionary_buy_role_weighted_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "30-day conviction-weighted net insider flow (discretionary buys +1.0x, discretionary sells -1.0x, 10b5-1 sells discounted to -0.25x, Code F tax withholding 0x)."
    )]
    pub discretionary_net_30d_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Latest trade date (YYYY-MM-DD) of corporate discretionary (non-10b5-1) sales."
    )]
    pub latest_discretionary_sell_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "CFTC Commitments of Traders Legacy Combined speculative (non-commercial) futures positioning with 26-week sample guard."
)]
pub struct CftcCotStats {
    #[schemars(description = "Hygiene status: ok, thin (<26 weekly reports), or missing.")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Latest ISO CFTC report date (YYYY-MM-DD).")]
    pub as_of: Option<String>,
    #[schemars(description = "CFTC contract market code (e.g. '13874A' for E-mini S&P 500).")]
    pub contract_code: String,
    #[schemars(description = "CFTC contract market name.")]
    pub market_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Total reportable futures+options open interest (contracts).")]
    pub open_interest_contracts: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Non-commercial (speculative) long positioning (contracts).")]
    pub noncomm_long_contracts: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Non-commercial (speculative) short positioning (contracts).")]
    pub noncomm_short_contracts: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Non-commercial (speculative) net positioning: long minus short (contracts)."
    )]
    pub noncomm_net_contracts: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Non-commercial net position as a percentage of total open interest (-100..100%)."
    )]
    pub noncomm_net_pct_oi: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "4-week change in non-commercial net contracts (contracts).")]
    pub noncomm_net_4w_change_contracts: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Empirical 52-week mid-rank percentile (0..100 scale) of noncomm_net_pct_oi; null when sample_weeks < 26."
    )]
    pub percentile_52w: Option<f64>,
    #[schemars(description = "Number of weekly CFTC COT reports in the lookback window.")]
    pub sample_weeks: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Detailed CFTC report classification when available ('tff' for financial futures or 'disaggregated' for commodities)."
    )]
    pub report_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Fast-money cohort label ('Leveraged Money' or 'Managed Money').")]
    pub fast_money_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Slow-money cohort label ('Asset Managers' or 'Producer/Merchant').")]
    pub slow_money_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Fast-money (Leveraged/Managed) net positioning (contracts).")]
    pub fast_money_net_contracts: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Fast-money net position as a percentage of total open interest.")]
    pub fast_money_net_pct_oi: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Empirical 52-week percentile of fast_money_net_pct_oi; null when sample < 26 weeks."
    )]
    pub fast_money_percentile_52w: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Slow-money (Asset Manager/Producer-Merchant) net positioning (contracts)."
    )]
    pub slow_money_net_contracts: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Slow-money net position as a percentage of total open interest.")]
    pub slow_money_net_pct_oi: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Empirical 52-week percentile of slow_money_net_pct_oi; null when sample < 26 weeks."
    )]
    pub slow_money_percentile_52w: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Spread in percentage points of open interest between fast-money net % OI and slow-money net % OI."
    )]
    pub fast_vs_slow_divergence_pp: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "52-week empirical percentile band of non-commercial net positioning."
    )]
    pub percentile_band: Option<PercentileBand>,
    #[serde(default)]
    #[schemars(description = "True when |fast_vs_slow_divergence_pp| >= 15 percentage points.")]
    pub fast_slow_divergence_elevated: bool,
}

pub fn compute_finra_short_stats(rows: &[DailyMetricRow]) -> FinraShortStats {
    let has_any_raw = rows.iter().any(|r| {
        r.finra_short_ratio.is_some()
            || (r.finra_short_vol.is_some() && r.finra_total_vol.is_some())
    });
    let mut raw_valid: Vec<(chrono::NaiveDate, &DailyMetricRow, f64)> = rows
        .iter()
        .filter_map(|r| {
            let date = chrono::NaiveDate::parse_from_str(r.trade_date.as_str(), "%Y-%m-%d").ok()?;
            let ratio = match (r.finra_short_vol, r.finra_total_vol) {
                (Some(sv), Some(tv)) => {
                    if sv.is_finite()
                        && tv.is_finite()
                        && sv >= 0.0
                        && tv > 0.0
                        && sv <= tv * (1.0 + 1e-6)
                    {
                        Some((sv / tv).clamp(0.0, 1.0))
                    } else {
                        None
                    }
                }
                _ => r
                    .finra_short_ratio
                    .filter(|v| v.is_finite() && *v >= 0.0 && *v <= 1.0 + 1e-6)
                    .map(|v| v.clamp(0.0, 1.0)),
            }?;
            Some((date, r, ratio))
        })
        .collect();
    raw_valid.sort_by_key(|(d, _, _)| *d);
    let valid_rows: Vec<(&DailyMetricRow, f64)> = match raw_valid.last().map(|(d, _, _)| *d) {
        Some(latest_date) => {
            let cutoff = latest_date - chrono::Duration::days(89);
            raw_valid
                .into_iter()
                .filter(|(d, _, _)| *d >= cutoff && *d <= latest_date)
                .map(|(_, r, ratio)| (r, ratio))
                .collect()
        }
        None => Vec::new(),
    };
    let Some(&(last, latest_ratio)) = valid_rows.last() else {
        return FinraShortStats {
            status: if has_any_raw {
                MetricStatus::Thin
            } else {
                MetricStatus::Missing
            },
            reason: Some(if has_any_raw {
                "FINRA Reg SHO rows present but contain no finite short-volume ratios".to_string()
            } else {
                "no FINRA Reg SHO short-volume rows cached".to_string()
            }),
            as_of: None,
            avg_10d_short_pct: None,
            median_90d_short_pct: None,
            latest_short_pct: None,
            latest_vs_10d_avg_pp: None,
            latest_short_vol_shares: None,
            latest_total_vol_shares: None,
            percentile_90d: None,
            sample_days: 0,
            percentile_band: None,
        };
    };

    let dated_ratios: Vec<(&str, f64)> = valid_rows
        .iter()
        .map(|(r, ratio)| (r.trade_date.as_str(), *ratio))
        .collect();
    let ratios: Vec<f64> = valid_rows.iter().map(|(_, ratio)| *ratio).collect();
    let rolling_10d = rolling_dated_means(&dated_ratios, 10, 7);
    let avg_10d = if ratios.len() < 10 {
        mean(&ratios)
    } else {
        let start_d =
            chrono::NaiveDate::parse_from_str(dated_ratios[dated_ratios.len() - 10].0, "%Y-%m-%d")
                .ok();
        let end_d =
            chrono::NaiveDate::parse_from_str(dated_ratios[dated_ratios.len() - 1].0, "%Y-%m-%d")
                .ok();
        let span_ok = start_d
            .zip(end_d)
            .is_some_and(|(s, e)| (e - s).num_days() <= 21);
        if span_ok {
            rolling_dated_means(&dated_ratios[dated_ratios.len() - 10..], 10, 7)
                .last()
                .copied()
        } else {
            None
        }
    };
    let med_90d = if rolling_10d.len() >= 10 {
        median(&rolling_10d)
    } else {
        median(&ratios)
    };

    let avg_10d_pct = avg_10d.map(|avg| round2(avg * 100.0));
    let med_90d_pct = med_90d.map(|med| round2(med * 100.0));
    let latest_short_pct = Some(round2(latest_ratio * 100.0));
    let latest_vs_10d_avg_pp = latest_short_pct
        .zip(avg_10d_pct)
        .map(|(lp, avg)| round2(lp - avg));

    let sample_days = ratios.len();
    let meets_guard = sample_days >= FINRA_MIN_SAMPLE_DAYS;
    let (status, reason) = if !meets_guard {
        (
            MetricStatus::Thin,
            Some(format!(
                "sample_days ({sample_days}) below {FINRA_MIN_SAMPLE_DAYS}-day guard"
            )),
        )
    } else if avg_10d.is_none() {
        (
            MetricStatus::Thin,
            Some("latest 10-trading-day FINRA window has a gap over 7 calendar days".into()),
        )
    } else if rolling_10d.len() < 10 {
        (
            MetricStatus::Thin,
            Some(format!(
                "valid 10-day FINRA windows ({}) below 10-window guard",
                rolling_10d.len()
            )),
        )
    } else {
        (MetricStatus::Ok, None)
    };
    let percentile_90d = match (status, avg_10d) {
        (MetricStatus::Ok, Some(avg)) => empirical_percentile(&rolling_10d, avg),
        _ => None,
    };

    FinraShortStats {
        status,
        reason,
        as_of: Some(last.trade_date.clone()),
        avg_10d_short_pct: avg_10d_pct,
        median_90d_short_pct: med_90d_pct,
        latest_short_pct,
        latest_vs_10d_avg_pp,
        latest_short_vol_shares: last.finra_short_vol.filter(|v| v.is_finite()).map(round2),
        latest_total_vol_shares: last.finra_total_vol.filter(|v| v.is_finite()).map(round2),
        percentile_90d,
        sample_days,
        percentile_band: classify_percentile_band(percentile_90d),
    }
}

fn insider_identity_key(t: &InsiderTxRecord) -> String {
    t.rpt_owner_cik
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(
            || t.insider_name.trim().to_ascii_uppercase(),
            str::to_string,
        )
}

/// Counts non-overlapping 14-calendar-day clusters involving `>= 2` distinct insiders.
#[must_use]
pub fn count_14d_clusters(txs: &[&InsiderTxRecord]) -> usize {
    let mut dated: Vec<(i32, String)> = txs
        .iter()
        .filter_map(|t| {
            NaiveDate::parse_from_str(t.trade_date.trim(), "%Y-%m-%d")
                .ok()
                .map(|d| (d.num_days_from_ce(), insider_identity_key(t)))
        })
        .collect();
    if dated.len() < 2 {
        return 0;
    }
    dated.sort_by_key(|(day, _)| *day);

    let mut clusters = 0usize;
    let mut start_idx = 0usize;
    while start_idx < dated.len() {
        let win_start = dated[start_idx].0;
        let mut insiders: HashSet<&str> = HashSet::new();
        let mut end_idx = start_idx;
        while end_idx < dated.len() && dated[end_idx].0 - win_start <= 13 {
            insiders.insert(dated[end_idx].1.as_str());
            end_idx += 1;
        }
        if insiders.len() >= 2 {
            // Non-overlapping cluster anchored to the cluster's first trade date.
            clusters += 1;
            start_idx = end_idx;
        } else {
            // Single-insider trade does not anchor a cluster; slide forward so later trades can pair.
            start_idx += 1;
        }
    }
    clusters
}

fn build_insider_bucket(txs: &[&InsiderTxRecord]) -> InsiderBucket {
    let mut total_usd = 0.0f64;
    let mut names: HashSet<String> = HashSet::new();
    for t in txs {
        total_usd += t.usd_value;
        names.insert(insider_identity_key(t));
    }
    InsiderBucket {
        tx_count: txs.len(),
        total_usd: round2(total_usd),
        distinct_insiders: names.len(),
        cluster_count_14d: count_14d_clusters(txs),
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct InsiderEvalContext<'a> {
    pub has_cik: bool,
    pub finra_sample_days: usize,
    pub sync_meta: Option<&'a InsiderSyncMetaRecord>,
    /// Optional `(now_ts, max_cache_age_hours)` to gate Form 4 staleness strictly on
    /// `sync_meta.updated_at` exceeding cache TTL.
    pub cache_freshness: Option<(i64, f64)>,
}

pub fn compute_insider_stats(
    txs: &[InsiderTxRecord],
    has_cik: bool,
    finra_sample_days: usize,
) -> InsiderStats {
    compute_insider_stats_inner(
        txs,
        InsiderEvalContext {
            has_cik,
            finra_sample_days,
            sync_meta: None,
            cache_freshness: None,
        },
        false,
    )
}

pub fn compute_insider_stats_with_context(
    txs: &[InsiderTxRecord],
    ctx: InsiderEvalContext<'_>,
) -> InsiderStats {
    let mut stats = compute_insider_stats_inner(txs, ctx, true);
    apply_insider_sync_meta_with_freshness(&mut stats, ctx.sync_meta, ctx.cache_freshness);
    stats
}

fn compute_insider_stats_inner(
    txs: &[InsiderTxRecord],
    ctx: InsiderEvalContext<'_>,
    require_sync_meta_when_empty: bool,
) -> InsiderStats {
    let has_cik = ctx.has_cik;
    let finra_sample_days = ctx.finra_sample_days;
    if txs.is_empty() && (!has_cik || (require_sync_meta_when_empty && ctx.sync_meta.is_none())) {
        let reason = if has_cik {
            "SEC Form 4 never synced".to_string()
        } else {
            "SEC CIK unresolved".to_string()
        };
        return InsiderStats {
            status: MetricStatus::Missing,
            reason: Some(reason),
            as_of: None,
            net_30d_usd: None,
            net_30d_window_end: None,
            latest_accession_no: None,
            latest_edgar_url: None,
            window_days: 90,
            confidence_flag: None,
            skipped_non_issuer_filings: None,
            truncated_by_fetch_cap: None,
            discretionary_buys: InsiderBucket::default(),
            plan_10b5_1_buys: None,
            plan_10b5_1_sells: InsiderBucket::default(),
            other_sells: InsiderBucket::default(),
            exercise_award_noise_90d_usd: None,
            tax_withholding_noise_90d_usd: None,
            exercise_financed_sells_90d_usd: None,
            ten_pct_owner_summary: None,
            notable_rows: None,
            other_sells_tone: Some(SignalTone::Muted),
            signal_regime: InsiderRegime::Quiet,
            discretionary_cluster_buy_30d: None,
            discretionary_buy_role_weighted_usd: None,
            discretionary_net_30d_usd: None,
            latest_discretionary_sell_date: None,
        };
    }

    // Partition corporate officers/directors, outside 10%-owner blockholders, and other filers in 1 pass.
    let mut corp_txs: Vec<&InsiderTxRecord> = Vec::with_capacity(txs.len());
    let mut ten_pct_only_txs: Vec<&InsiderTxRecord> = Vec::new();
    let mut has_other_filer_txs = false;
    for t in txs {
        if t.is_corporate_insider {
            corp_txs.push(t);
        } else if t.is_ten_pct_owner {
            ten_pct_only_txs.push(t);
        } else {
            has_other_filer_txs = true;
        }
    }

    let ten_pct_owner_summary = if ten_pct_only_txs.is_empty() {
        None
    } else {
        let mut buys_usd = 0.0;
        let mut sells_usd = 0.0;
        let mut owners: HashSet<String> = HashSet::new();
        for t in &ten_pct_only_txs {
            match t.effective_tx_class() {
                Form4TxClass::DiscretionaryOpenMarketBuy | Form4TxClass::PlannedOpenMarketBuy => {
                    owners.insert(insider_identity_key(t));
                    if t.usd_value.is_finite() {
                        buys_usd += t.usd_value;
                    }
                }
                Form4TxClass::DiscretionaryOpenMarketSell | Form4TxClass::Planned10b51Sell => {
                    owners.insert(insider_identity_key(t));
                    if t.usd_value.is_finite() {
                        sells_usd += t.usd_value;
                    }
                }
                Form4TxClass::TaxWithholding | Form4TxClass::DerivativeOrGrantMechanic => {}
            }
        }
        (!owners.is_empty()).then(|| TenPctOwnerSummary {
            buys_usd: round2(buys_usd),
            sells_usd: round2(sells_usd),
            distinct_owners: owners.len(),
        })
    };

    let mut disc_buys: Vec<&InsiderTxRecord> = Vec::new();
    let mut plan_buys: Vec<&InsiderTxRecord> = Vec::new();
    let mut plan_sells: Vec<&InsiderTxRecord> = Vec::new();
    let mut other_sells: Vec<&InsiderTxRecord> = Vec::new();
    let mut exercise_noise_sum = 0.0;
    let mut tax_noise_sum = 0.0;
    let mut corp_open_market: Vec<&InsiderTxRecord> = Vec::new();

    for &t in &corp_txs {
        if !t.usd_value.is_finite() {
            continue;
        }
        match t.effective_tx_class() {
            Form4TxClass::DiscretionaryOpenMarketBuy => {
                corp_open_market.push(t);
                disc_buys.push(t);
            }
            Form4TxClass::PlannedOpenMarketBuy => {
                corp_open_market.push(t);
                plan_buys.push(t);
            }
            Form4TxClass::Planned10b51Sell => {
                corp_open_market.push(t);
                plan_sells.push(t);
            }
            Form4TxClass::DiscretionaryOpenMarketSell => {
                corp_open_market.push(t);
                other_sells.push(t);
            }
            Form4TxClass::TaxWithholding => {
                tax_noise_sum += t.usd_value;
            }
            Form4TxClass::DerivativeOrGrantMechanic => {
                exercise_noise_sum += t.usd_value;
            }
        }
    }

    let discretionary_buys = build_insider_bucket(&disc_buys);
    let plan_10b5_1_buys = if plan_buys.is_empty() {
        None
    } else {
        Some(build_insider_bucket(&plan_buys))
    };
    let plan_10b5_1_sells = build_insider_bucket(&plan_sells);
    let other_sells_bucket = build_insider_bucket(&other_sells);

    // Noise accounting: M/C/A/G/I exercises, awards, gifts and derivatives, plus code-F
    // tax withholding, are stored but excluded from every signal bucket above.
    let exercise_award_noise_90d_usd =
        (exercise_noise_sum > 0.0).then(|| round2(exercise_noise_sum));
    let tax_withholding_noise_90d_usd = (tax_noise_sum > 0.0).then(|| round2(tax_noise_sum));
    let exercise_financed_sells_90d_usd = {
        let sum = summarize_exercise_financed_sells(&corp_txs);
        (sum > 0.0).then(|| round2(sum))
    };

    let mut notable: Vec<&InsiderTxRecord> = Vec::with_capacity(5);
    let mut picked_ids: HashSet<(&str, i64)> = HashSet::new();

    pick_notable_from_group(&disc_buys, 2, &mut notable, &mut picked_ids);
    pick_notable_from_group(&other_sells, 3, &mut notable, &mut picked_ids);
    if notable.len() < 5 {
        let rem = 5 - notable.len();
        pick_notable_from_group(&plan_sells, rem, &mut notable, &mut picked_ids);
    }
    if notable.len() < 5 && !plan_buys.is_empty() {
        let rem = 5 - notable.len();
        pick_notable_from_group(&plan_buys, rem, &mut notable, &mut picked_ids);
    }
    notable.truncate(5);

    let notable_rows = if notable.is_empty() {
        None
    } else {
        let rows = notable
            .into_iter()
            .map(|t| {
                let stake_chg_pct = compute_stake_change_pct(t);
                vec![
                    json!(t.trade_date),
                    json!(t.insider_name),
                    json!(t.insider_title),
                    json!(t.tx_code),
                    json!(round2(t.shares)),
                    json!(round2(t.price)),
                    json!(round2(t.usd_value)),
                    json!(stake_chg_pct),
                    json!(t.is_10b5_1),
                ]
            })
            .collect();
        Some(CompactTable::new(
            &[
                "trade_date",
                "insider",
                "title",
                "side",
                "shares",
                "price_usd",
                "value_usd",
                "stake_chg_pct",
                "is_10b5_1",
            ],
            rows,
        ))
    };

    let as_of = corp_open_market
        .iter()
        .map(|t| t.trade_date.as_str())
        .max()
        .or_else(|| txs.iter().map(|t| t.trade_date.as_str()).max())
        .map(String::from);
    let latest_accession_no = txs
        .iter()
        .max_by(|a, b| {
            a.filing_date
                .cmp(&b.filing_date)
                .then_with(|| a.accession_no.cmp(&b.accession_no))
                .then_with(|| a.line_idx.cmp(&b.line_idx))
        })
        .map(|tx| tx.accession_no.clone());
    let latest_trade_date = if has_cik {
        corp_open_market
            .iter()
            .filter_map(|tx| NaiveDate::parse_from_str(&tx.trade_date, "%Y-%m-%d").ok())
            .max()
    } else {
        None
    };
    let net_30d_window_end = latest_trade_date.map(|d| d.format("%Y-%m-%d").to_string());
    let discretionary_cluster_buy_30d = compute_discretionary_cluster_buy_30d(&disc_buys);
    let discretionary_buy_role_weighted_usd = if disc_buys.is_empty() {
        None
    } else {
        Some(round2(
            disc_buys
                .iter()
                .map(|t| {
                    let role = classify_insider_role(
                        t.is_officer,
                        t.is_corporate_insider,
                        t.is_ten_pct_owner,
                        &t.insider_title,
                    );
                    t.usd_value * role.weight()
                })
                .sum(),
        ))
    };

    let (net_30d_usd, discretionary_net_30d_usd) = if has_cik {
        let (net, disc_net) = latest_trade_date
            // zero-fill: reachable only when no corporate open-market P/S trade exists in 90d
            .map_or((0.0, 0.0), |latest| {
                let start = latest - chrono::Duration::days(29);
                corp_open_market
                    .iter()
                    .filter(|tx| {
                        NaiveDate::parse_from_str(&tx.trade_date, "%Y-%m-%d")
                            .is_ok_and(|date| date >= start && date <= latest)
                    })
                    .fold((0.0, 0.0), |(net_acc, disc_acc), tx| {
                        let (raw, weighted) = match tx.effective_tx_class() {
                            Form4TxClass::DiscretionaryOpenMarketBuy => {
                                (tx.usd_value, tx.usd_value)
                            }
                            Form4TxClass::PlannedOpenMarketBuy => {
                                (tx.usd_value, 0.5 * tx.usd_value)
                            }
                            Form4TxClass::DiscretionaryOpenMarketSell => {
                                (-tx.usd_value, -tx.usd_value)
                            }
                            Form4TxClass::Planned10b51Sell => (-tx.usd_value, 0.0),
                            Form4TxClass::TaxWithholding
                            | Form4TxClass::DerivativeOrGrantMechanic => (0.0, 0.0),
                        };
                        (net_acc + raw, disc_acc + weighted)
                    })
            });
        (Some(round2(net)), Some(round2(disc_net)))
    } else {
        (None, None)
    };

    let (status, reason, confidence_flag) = if corp_open_market.is_empty()
        && ten_pct_only_txs.is_empty()
        && !has_other_filer_txs
    {
        (
            MetricStatus::Ok,
            Some("no open-market Form 4 P/S trades in 90d".to_string()),
            Some("issuer_cik_verified".to_string()),
        )
    } else if corp_open_market.is_empty() {
        (
            MetricStatus::Ok,
            Some("no corporate officer/director open-market Form 4 trades in 90d (outside 10%-owner trades separated)".to_string()),
            Some("issuer_cik_verified".to_string()),
        )
    } else if finra_sample_days > 0
        && finra_sample_days < FINRA_MIN_SAMPLE_DAYS
        && other_sells_bucket.tx_count > 0
    {
        (
            MetricStatus::Suspect,
            Some(
                "sales occurred during thin post-IPO trading window; may reflect offering liquidity"
                    .to_string(),
            ),
            Some("post_ipo_window".to_string()),
        )
    } else {
        (
            MetricStatus::Ok,
            None,
            Some("issuer_cik_verified".to_string()),
        )
    };

    let other_sells_tone = if other_sells_bucket.tx_count == 0 {
        SignalTone::Muted
    } else if other_sells_bucket.total_usd >= 1_000_000.0
        || other_sells_bucket.cluster_count_14d > 0
    {
        SignalTone::Danger
    } else {
        SignalTone::Warning
    };
    let signal_regime = match (
        discretionary_buys.distinct_insiders,
        other_sells_bucket.distinct_insiders,
    ) {
        (b, 0) if b > 0 => InsiderRegime::NetBuying,
        (0, s) if s >= 2 => InsiderRegime::ClusteredSelling,
        (0, 0) => InsiderRegime::Quiet,
        _ => InsiderRegime::Mixed,
    };

    InsiderStats {
        status,
        reason,
        as_of,
        net_30d_usd,
        net_30d_window_end,
        latest_accession_no,
        latest_edgar_url: None,
        window_days: 90,
        confidence_flag,
        skipped_non_issuer_filings: None,
        truncated_by_fetch_cap: None,
        discretionary_buys,
        plan_10b5_1_buys,
        plan_10b5_1_sells,
        other_sells: other_sells_bucket,
        exercise_award_noise_90d_usd,
        tax_withholding_noise_90d_usd,
        exercise_financed_sells_90d_usd,
        ten_pct_owner_summary,
        notable_rows,
        other_sells_tone: Some(other_sells_tone),
        signal_regime,
        discretionary_cluster_buy_30d,
        discretionary_buy_role_weighted_usd,
        discretionary_net_30d_usd,
        latest_discretionary_sell_date: other_sells
            .iter()
            .filter_map(|t| {
                NaiveDate::parse_from_str(t.trade_date.trim(), "%Y-%m-%d")
                    .ok()
                    .map(|d| (d, t.trade_date.trim().to_string()))
            })
            .max_by_key(|(d, _)| *d)
            .map(|(_, s)| s),
    }
}

fn compute_discretionary_cluster_buy_30d(
    disc_buys: &[&InsiderTxRecord],
) -> Option<DiscretionaryClusterBuy30d> {
    let mut dated: Vec<(NaiveDate, &InsiderTxRecord)> = disc_buys
        .iter()
        .filter_map(|&t| {
            NaiveDate::parse_from_str(t.trade_date.trim(), "%Y-%m-%d")
                .ok()
                .map(|d| (d, t))
        })
        .collect();
    if dated.is_empty() {
        return None;
    }
    dated.sort_by_key(|(d, _)| *d);

    let mut distinct_dates: Vec<NaiveDate> = dated.iter().map(|(d, _)| *d).collect();
    distinct_dates.dedup();

    let mut best: Option<DiscretionaryClusterBuy30d> = None;
    for end_date in distinct_dates {
        let start_date = end_date - chrono::Duration::days(29);
        let mut insiders: HashSet<String> = HashSet::new();
        let mut c_suite: HashSet<String> = HashSet::new();
        let mut officers: HashSet<String> = HashSet::new();
        let mut tx_count = 0usize;
        let mut total_usd = 0.0f64;
        let mut role_weighted_usd = 0.0f64;
        let mut stake_increases: Vec<f64> = Vec::new();

        for (d, t) in &dated {
            if *d < start_date || *d > end_date {
                continue;
            }
            tx_count += 1;
            total_usd += t.usd_value;
            let key = insider_identity_key(t);
            insiders.insert(key.clone());
            let role = classify_insider_role(
                t.is_officer,
                t.is_corporate_insider,
                t.is_ten_pct_owner,
                &t.insider_title,
            );
            role_weighted_usd += t.usd_value * role.weight();
            match role {
                InsiderRoleTier::CSuite => {
                    c_suite.insert(key);
                }
                InsiderRoleTier::Officer => {
                    officers.insert(key);
                }
                InsiderRoleTier::Director
                | InsiderRoleTier::TenPctOwner
                | InsiderRoleTier::Other => {}
            }
            if let Some(pct) = compute_stake_change_pct(t).filter(|p| p.is_finite() && *p >= 0.0) {
                stake_increases.push(pct);
            }
        }

        let cand = DiscretionaryClusterBuy30d {
            distinct_insiders: insiders.len(),
            c_suite_insiders: c_suite.len(),
            officer_insiders: officers.len(),
            tx_count,
            total_usd: round2(total_usd),
            role_weighted_usd: round2(role_weighted_usd),
            median_stake_increase_pct: median(&stake_increases).map(round2),
            window_start: Some(start_date.format("%Y-%m-%d").to_string()),
            window_end: Some(end_date.format("%Y-%m-%d").to_string()),
        };
        let replace = match &best {
            None => true,
            Some(prev) => cand
                .distinct_insiders
                .cmp(&prev.distinct_insiders)
                .then_with(|| cand.role_weighted_usd.total_cmp(&prev.role_weighted_usd))
                .then_with(|| cand.window_end.as_deref().cmp(&prev.window_end.as_deref()))
                .is_gt(),
        };
        if replace {
            best = Some(cand);
        }
    }
    best
}

fn summarize_exercise_financed_sells(corp_txs: &[&InsiderTxRecord]) -> f64 {
    let mut ex_by_insider: std::collections::HashMap<String, Vec<(i32, f64)>> =
        std::collections::HashMap::new();
    for t in corp_txs.iter().filter(|t| {
        matches!(t.tx_code.as_str(), "M" | "C" | "A") && t.shares.is_finite() && t.shares > 0.0
    }) {
        if let Ok(d) = NaiveDate::parse_from_str(t.trade_date.trim(), "%Y-%m-%d") {
            ex_by_insider
                .entry(insider_identity_key(t))
                .or_default()
                .push((d.num_days_from_ce(), t.shares));
        }
    }
    if ex_by_insider.is_empty() {
        return 0.0;
    }
    for lots in ex_by_insider.values_mut() {
        lots.sort_by_key(|(day, _)| *day);
    }

    let mut sells: Vec<(i32, String, f64, f64)> = corp_txs
        .iter()
        .filter(|t| {
            t.effective_tx_class() == Form4TxClass::DiscretionaryOpenMarketSell
                && t.usd_value.is_finite()
                && t.shares.is_finite()
                && t.shares > 0.0
        })
        .filter_map(|t| {
            NaiveDate::parse_from_str(t.trade_date.trim(), "%Y-%m-%d")
                .ok()
                .map(|d| {
                    (
                        d.num_days_from_ce(),
                        insider_identity_key(t),
                        t.shares,
                        t.usd_value,
                    )
                })
        })
        .collect();
    sells.sort_by_key(|(day, _, _, _)| *day);

    let mut total = 0.0;
    for (sell_day, owner, sell_shares, sell_usd) in sells {
        let Some(lots) = ex_by_insider.get_mut(&owner) else {
            continue;
        };
        let mut rem_sell = sell_shares;
        let mut covered = 0.0;
        for (ex_day, rem_ex) in lots.iter_mut() {
            if rem_sell <= 0.0 {
                break;
            }
            if *rem_ex <= 0.0 || sell_day < *ex_day || sell_day - *ex_day > 30 {
                continue;
            }
            let take = rem_sell.min(*rem_ex);
            *rem_ex -= take;
            rem_sell -= take;
            covered += take;
        }
        if covered > 0.0 {
            total += sell_usd * (covered / sell_shares).clamp(0.0, 1.0);
        }
    }
    total
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Form144SupplySummary {
    pub distinct_insiders: usize,
    pub filing_count: usize,
    pub unparsed_count: usize,
}

/// Counts distinct discretionary (non-10b5-1) Form 144 sellers within `[as_of - 90d ..= as_of + 2d]`.
/// Deduplicates `144/A` amendments by `(seller_key, approx_sale_or_filing_date)`, excludes
/// `is_10b5_1 == Some(true)`, and fails closed on unparsed (`xml_parsed == false`) issuer-row shells.
#[must_use]
pub(crate) fn summarize_form144_supply_90d(
    events: &[SecAcuteEventRecord],
    as_of: Option<NaiveDate>,
) -> Form144SupplySummary {
    let mut unparsed_count = 0usize;
    let mut parsed_discretionary: Vec<(&SecAcuteEventRecord, String, String)> = Vec::new();
    for ev in events {
        if ev.event_kind != SecAcuteEventKind::Form144PlannedSale {
            continue;
        }
        if let Some(ref_d) = as_of {
            let Ok(fd) = NaiveDate::parse_from_str(ev.filing_date.trim(), "%Y-%m-%d") else {
                continue;
            };
            let age = (ref_d - fd).num_days();
            if !(-super::flags::MAX_FUTURE_SKEW_DAYS..=90).contains(&age) {
                continue;
            }
        }
        if !ev.xml_parsed {
            unparsed_count += 1;
            continue;
        }
        if ev.is_10b5_1 == Some(true) {
            continue;
        }
        let seller_key = ev
            .seller_cik
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_uppercase())
            .or_else(|| {
                ev.seller_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_ascii_uppercase())
            });
        let Some(seller_key) = seller_key else {
            unparsed_count += 1;
            continue;
        };
        let sale_anchor = ev
            .approx_sale_date
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| ev.filing_date.trim())
            .to_string();
        parsed_discretionary.push((ev, seller_key, sale_anchor));
    }

    // Prefer `144/A` amendment and latest filing_date/accession when deduplicating notices.
    parsed_discretionary.sort_by(|(a, _, _), (b, _, _)| {
        b.form
            .trim()
            .ends_with("/A")
            .cmp(&a.form.trim().ends_with("/A"))
            .then_with(|| b.filing_date.cmp(&a.filing_date))
            .then_with(|| b.accession_no.cmp(&a.accession_no))
    });

    let mut seen_notices: HashSet<(String, String)> = HashSet::new();
    let mut distinct_sellers: HashSet<String> = HashSet::new();
    let mut filing_count = 0usize;
    for (_, seller, sale_anchor) in parsed_discretionary {
        if seen_notices.insert((seller.clone(), sale_anchor)) {
            distinct_sellers.insert(seller);
            filing_count += 1;
        }
    }

    Form144SupplySummary {
        distinct_insiders: distinct_sellers.len(),
        filing_count,
        unparsed_count,
    }
}

#[must_use]
pub(super) fn compute_stake_change_pct(t: &InsiderTxRecord) -> Option<f64> {
    let post = t.post_tx_shares.filter(|v| v.is_finite() && *v >= 0.0)?;
    if !t.shares.is_finite() || t.shares <= 0.0 {
        return None;
    }
    match t.effective_tx_class() {
        Form4TxClass::DiscretionaryOpenMarketBuy | Form4TxClass::PlannedOpenMarketBuy => {
            let pre = t
                .pre_tx_shares
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(post - t.shares);
            if pre >= 1.0 {
                Some(round2((t.shares / pre) * 100.0))
            } else if pre >= -1e-6 && post > 0.0 {
                Some(100.0)
            } else {
                None
            }
        }
        Form4TxClass::DiscretionaryOpenMarketSell | Form4TxClass::Planned10b51Sell => {
            let pre = t
                .pre_tx_shares
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(post + t.shares);
            if pre >= 1.0 {
                Some(round2(-(t.shares / pre) * 100.0))
            } else {
                None
            }
        }
        Form4TxClass::TaxWithholding | Form4TxClass::DerivativeOrGrantMechanic => None,
    }
}

/// Attaches Form 4 sync hygiene metadata (non-issuer skips and fetch-cap truncation) to `InsiderStats`.
pub fn apply_insider_sync_meta(insiders: &mut InsiderStats, meta: Option<&InsiderSyncMetaRecord>) {
    apply_insider_sync_meta_with_freshness(insiders, meta, None);
}

/// Attaches Form 4 sync hygiene metadata and TTL freshness gating to `InsiderStats`.
pub fn apply_insider_sync_meta_with_freshness(
    insiders: &mut InsiderStats,
    meta: Option<&InsiderSyncMetaRecord>,
    cache_freshness: Option<(i64, f64)>,
) {
    let Some(m) = meta else { return };
    if m.skipped_non_issuer_filings > 0 {
        insiders.skipped_non_issuer_filings = Some(m.skipped_non_issuer_filings);
    }
    if let Some((now_ts, max_age_hours)) = cache_freshness {
        let age_hours = (now_ts.saturating_sub(m.updated_at).max(0) as f64) / 3600.0;
        let is_stale = max_age_hours <= 0.0 || age_hours > max_age_hours;
        if is_stale {
            let stale_note =
                format!("Form 4 cache is stale ({age_hours:.1}h old > {max_age_hours:.0}h TTL)");
            if insiders.status == MetricStatus::Ok {
                insiders.status = MetricStatus::Thin;
                insiders.confidence_flag = Some("form4_cache_stale".to_string());
            } else if insiders.confidence_flag.is_none()
                || insiders.confidence_flag.as_deref() == Some("issuer_cik_verified")
            {
                insiders.confidence_flag = Some("form4_cache_stale".to_string());
            }
            insiders.reason = Some(match insiders.reason.take() {
                Some(existing) => format!("{existing}; {stale_note}"),
                None => stale_note,
            });
        }
    }
    if m.truncated_by_fetch_cap {
        insiders.truncated_by_fetch_cap = Some(true);
        let trunc_note = if m.skipped_non_issuer_filings > 0 {
            format!(
                "Form 4 fetch cap reached after skipping {} non-issuer filings; 90-day coverage may be incomplete",
                m.skipped_non_issuer_filings
            )
        } else {
            "Form 4 fetch cap reached; 90-day coverage may be incomplete".to_string()
        };
        if insiders.status == MetricStatus::Ok {
            insiders.confidence_flag = Some("fetch_cap_truncated".to_string());
            insiders.status = MetricStatus::Thin;
            insiders.reason = Some(trunc_note);
        } else {
            if insiders.confidence_flag.is_none() {
                insiders.confidence_flag = Some("fetch_cap_truncated".to_string());
            }
            insiders.reason = Some(match insiders.reason.take() {
                Some(existing) => format!("{existing}; {trunc_note}"),
                None => trunc_note,
            });
        }
    }
}

fn pick_notable_from_group<'a>(
    group: &[&'a InsiderTxRecord],
    limit: usize,
    out: &mut Vec<&'a InsiderTxRecord>,
    picked_ids: &mut HashSet<(&'a str, i64)>,
) {
    if group.is_empty() || limit == 0 {
        return;
    }
    let mut sorted: Vec<&'a InsiderTxRecord> = group.to_vec();
    sorted.sort_by(|a, b| {
        let a_wt = a.usd_value
            * classify_insider_role(
                a.is_officer,
                a.is_corporate_insider,
                a.is_ten_pct_owner,
                &a.insider_title,
            )
            .weight();
        let b_wt = b.usd_value
            * classify_insider_role(
                b.is_officer,
                b.is_corporate_insider,
                b.is_ten_pct_owner,
                &b.insider_title,
            )
            .weight();
        b_wt.total_cmp(&a_wt)
            .then_with(|| b.usd_value.total_cmp(&a.usd_value))
            .then_with(|| b.trade_date.cmp(&a.trade_date))
            .then_with(|| a.accession_no.cmp(&b.accession_no))
            .then_with(|| a.line_idx.cmp(&b.line_idx))
    });

    let mut added = 0usize;
    let mut seen_insiders: HashSet<String> = HashSet::new();
    // Pass 1: one largest row per distinct insider
    for t in &sorted {
        if added >= limit {
            break;
        }
        let key = (t.accession_no.as_str(), t.line_idx);
        let name = insider_identity_key(t);
        if !picked_ids.contains(&key) && seen_insiders.insert(name) {
            picked_ids.insert(key);
            out.push(*t);
            added += 1;
        }
    }
    // Pass 2: backfill largest remaining rows within the group
    if added < limit {
        for t in &sorted {
            if added >= limit {
                break;
            }
            let key = (t.accession_no.as_str(), t.line_idx);
            if picked_ids.insert(key) {
                out.push(*t);
                added += 1;
            }
        }
    }
}

pub fn compute_cftc_cot_stats(
    rows: &[CftcCotRecord],
    fallback_code: &str,
    fallback_name: &str,
) -> CftcCotStats {
    // Sort chronologically by parsed report date, keeping the last row per date.
    let by_date: BTreeMap<NaiveDate, &CftcCotRecord> = rows
        .iter()
        .filter_map(|r| {
            NaiveDate::parse_from_str(&r.report_date, "%Y-%m-%d")
                .ok()
                .map(|d| (d, r))
        })
        .collect();
    let deduped: Vec<(NaiveDate, &CftcCotRecord)> = by_date.into_iter().collect();

    let Some(&(latest_dt, last)) = deduped.last() else {
        return CftcCotStats {
            status: MetricStatus::Missing,
            reason: Some("no CFTC COT weekly reports cached".to_string()),
            as_of: None,
            contract_code: fallback_code.to_string(),
            market_name: fallback_name.to_string(),
            open_interest_contracts: None,
            noncomm_long_contracts: None,
            noncomm_short_contracts: None,
            noncomm_net_contracts: None,
            noncomm_net_pct_oi: None,
            noncomm_net_4w_change_contracts: None,
            percentile_52w: None,
            sample_weeks: 0,
            report_type: None,
            fast_money_label: None,
            slow_money_label: None,
            fast_money_net_contracts: None,
            fast_money_net_pct_oi: None,
            fast_money_percentile_52w: None,
            slow_money_net_contracts: None,
            slow_money_net_pct_oi: None,
            slow_money_percentile_52w: None,
            fast_vs_slow_divergence_pp: None,
            percentile_band: None,
            fast_slow_divergence_elevated: false,
        };
    };

    if !last.open_interest.is_finite() || last.open_interest <= 0.0 || !last.noncomm_net.is_finite()
    {
        return CftcCotStats {
            status: MetricStatus::Suspect,
            reason: Some("latest CFTC COT open interest is non-positive".to_string()),
            as_of: Some(last.report_date.clone()),
            contract_code: last.contract_code.clone(),
            market_name: last.market_name.clone(),
            open_interest_contracts: last
                .open_interest
                .is_finite()
                .then(|| round2(last.open_interest)),
            noncomm_long_contracts: last
                .noncomm_long
                .is_finite()
                .then(|| round2(last.noncomm_long)),
            noncomm_short_contracts: last
                .noncomm_short
                .is_finite()
                .then(|| round2(last.noncomm_short)),
            noncomm_net_contracts: last
                .noncomm_net
                .is_finite()
                .then(|| round2(last.noncomm_net)),
            noncomm_net_pct_oi: None,
            noncomm_net_4w_change_contracts: None,
            percentile_52w: None,
            sample_weeks: 0,
            report_type: last.report_type.clone(),
            fast_money_label: None,
            slow_money_label: None,
            fast_money_net_contracts: last.fast_money_net.filter(|v| v.is_finite()).map(round2),
            fast_money_net_pct_oi: None,
            fast_money_percentile_52w: None,
            slow_money_net_contracts: last.slow_money_net.filter(|v| v.is_finite()).map(round2),
            slow_money_net_pct_oi: None,
            slow_money_percentile_52w: None,
            fast_vs_slow_divergence_pp: None,
            percentile_band: None,
            fast_slow_divergence_elevated: false,
        };
    }

    let cutoff_52w = latest_dt - chrono::Duration::days(364);
    let window_52w: Vec<&CftcCotRecord> = deduped
        .iter()
        .filter(|(dt, _)| *dt > cutoff_52w)
        .map(|(_, r)| *r)
        .collect();

    let pct_series: Vec<f64> = window_52w
        .iter()
        .filter(|r| {
            r.open_interest.is_finite() && r.open_interest > 0.0 && r.noncomm_net.is_finite()
        })
        .map(|r| (r.noncomm_net / r.open_interest) * 100.0)
        .collect();

    let latest_pct = (last.noncomm_net / last.open_interest) * 100.0;
    let sample_weeks = pct_series.len();
    let meets_guard = sample_weeks >= CFTC_MIN_SAMPLE_WEEKS;
    let (status, reason) = if meets_guard {
        (MetricStatus::Ok, None)
    } else {
        (
            MetricStatus::Thin,
            Some(format!(
                "sample_weeks ({sample_weeks}) below {CFTC_MIN_SAMPLE_WEEKS}-week guard"
            )),
        )
    };

    let percentile_52w = if meets_guard {
        empirical_percentile(&pct_series, latest_pct)
    } else {
        None
    };

    let target_4w = latest_dt - chrono::Duration::days(28);
    let noncomm_net_4w_change_contracts = deduped
        .iter()
        .take(deduped.len().saturating_sub(1))
        .filter_map(|(d, r)| {
            if !r.noncomm_net.is_finite() || *d >= latest_dt {
                return None;
            }
            let diff = (*d - target_4w).num_days().abs();
            (diff <= 7).then_some((diff, r.noncomm_net))
        })
        .min_by_key(|(diff, _)| *diff)
        .map(|(_, prev_net)| round2(last.noncomm_net - prev_net));

    let report_type = last.report_type.clone();
    let (fast_money_label, slow_money_label) = match report_type
        .as_deref()
        .and_then(crate::sources::cftc::CftcDetailedKind::from_str_code)
    {
        Some(kind) => (
            Some(kind.fast_money_label().to_string()),
            Some(kind.slow_money_label().to_string()),
        ),
        None => (None, None),
    };

    let fast_pct_series: Vec<f64> = window_52w
        .iter()
        .filter(|r| r.open_interest.is_finite() && r.open_interest > 0.0)
        .filter_map(|r| {
            r.fast_money_net
                .filter(|v| v.is_finite())
                .map(|net| (net / r.open_interest) * 100.0)
        })
        .collect();
    let slow_pct_series: Vec<f64> = window_52w
        .iter()
        .filter(|r| r.open_interest.is_finite() && r.open_interest > 0.0)
        .filter_map(|r| {
            r.slow_money_net
                .filter(|v| v.is_finite())
                .map(|net| (net / r.open_interest) * 100.0)
        })
        .collect();

    let fast_money_net_pct_oi = last
        .fast_money_net
        .filter(|v| v.is_finite())
        .map(|net| (net / last.open_interest) * 100.0);
    let slow_money_net_pct_oi = last
        .slow_money_net
        .filter(|v| v.is_finite())
        .map(|net| (net / last.open_interest) * 100.0);

    let fast_money_percentile_52w = fast_money_net_pct_oi.and_then(|latest_fast| {
        if fast_pct_series.len() >= CFTC_MIN_SAMPLE_WEEKS {
            empirical_percentile(&fast_pct_series, latest_fast)
        } else {
            None
        }
    });
    let slow_money_percentile_52w = slow_money_net_pct_oi.and_then(|latest_slow| {
        if slow_pct_series.len() >= CFTC_MIN_SAMPLE_WEEKS {
            empirical_percentile(&slow_pct_series, latest_slow)
        } else {
            None
        }
    });
    let fast_vs_slow_divergence_pp = match (fast_money_net_pct_oi, slow_money_net_pct_oi) {
        (Some(f), Some(s)) => Some(round2(f - s)),
        _ => None,
    };
    let fast_slow_divergence_elevated = fast_money_net_pct_oi
        .zip(slow_money_net_pct_oi)
        .is_some_and(|(f, s)| (f - s).abs() >= COT_SPLIT_MIN_DIV_PP);

    CftcCotStats {
        status,
        reason,
        as_of: Some(last.report_date.clone()),
        contract_code: last.contract_code.clone(),
        market_name: last.market_name.clone(),
        open_interest_contracts: Some(round2(last.open_interest)),
        noncomm_long_contracts: last
            .noncomm_long
            .is_finite()
            .then(|| round2(last.noncomm_long)),
        noncomm_short_contracts: last
            .noncomm_short
            .is_finite()
            .then(|| round2(last.noncomm_short)),
        noncomm_net_contracts: Some(round2(last.noncomm_net)),
        noncomm_net_pct_oi: Some(round2(latest_pct)),
        noncomm_net_4w_change_contracts,
        percentile_52w,
        sample_weeks,
        report_type,
        fast_money_label,
        slow_money_label,
        fast_money_net_contracts: last.fast_money_net.filter(|v| v.is_finite()).map(round2),
        fast_money_net_pct_oi: fast_money_net_pct_oi.map(round2),
        fast_money_percentile_52w,
        slow_money_net_contracts: last.slow_money_net.filter(|v| v.is_finite()).map(round2),
        slow_money_net_pct_oi: slow_money_net_pct_oi.map(round2),
        slow_money_percentile_52w,
        fast_vs_slow_divergence_pp,
        percentile_band: classify_percentile_band(percentile_52w),
        fast_slow_divergence_elevated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form4_10b5_1_sale_has_zero_weight_in_discretionary_net_30d() {
        let base_tx =
            |accession_no: &str, tx_code: &str, is_10b5_1: bool, usd_value: f64| InsiderTxRecord {
                accession_no: accession_no.into(),
                line_idx: 0,
                symbol: "TEST".into(),
                filing_date: "2026-12-10".into(),
                trade_date: "2026-12-09".into(),
                insider_name: "Exec".into(),
                insider_title: "CEO".into(),
                tx_code: tx_code.into(),
                shares: usd_value / 100.0,
                price: 100.0,
                usd_value,
                is_10b5_1,
                is_corporate_insider: true,
                is_ten_pct_owner: false,
                ownership_type: "D".into(),
                nature_of_ownership: None,
                post_tx_shares: Some(10_000.0),
                rpt_owner_cik: Some("0000000001".into()),
                is_amendment: false,
                pre_tx_shares: None,
                is_plan_flagged: is_10b5_1,
                is_footnote_10b5_1: false,
                is_tax_withholding: false,
                ..Default::default()
            };

        let sale_only = vec![base_tx("0001-26-000001", "S", true, 20_000_000.0)];
        let stats_sale_only = compute_insider_stats(&sale_only, true, 30);
        assert_eq!(stats_sale_only.net_30d_usd, Some(-20_000_000.0));
        assert_eq!(stats_sale_only.discretionary_net_30d_usd, Some(0.0));

        let mixed = vec![
            base_tx("0001-26-000001", "S", true, 20_000_000.0),
            base_tx("0001-26-000002", "P", false, 250_000.0),
        ];
        let stats_mixed = compute_insider_stats(&mixed, true, 30);
        assert_eq!(stats_mixed.net_30d_usd, Some(-19_750_000.0));
        assert_eq!(stats_mixed.discretionary_net_30d_usd, Some(250_000.0));
    }

    #[test]
    fn finra_short_stats_handles_unsorted_input_rows() {
        let base = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
        let mut rows: Vec<DailyMetricRow> = (0..25)
            .map(|i| DailyMetricRow {
                symbol: "TEST".into(),
                trade_date: (base + chrono::Duration::days(i))
                    .format("%Y-%m-%d")
                    .to_string(),
                wiki_views: None,
                finra_short_vol: Some(400.0 + i as f64 * 10.0),
                finra_total_vol: Some(1000.0),
                finra_short_ratio: Some(0.40 + i as f64 * 0.01),
                updated_at: 0,
            })
            .collect();
        let expected_as_of = rows.last().unwrap().trade_date.clone();
        rows.reverse();
        let stats = compute_finra_short_stats(&rows);
        assert_eq!(stats.status, MetricStatus::Ok);
        assert_eq!(stats.as_of.as_deref(), Some(expected_as_of.as_str()));
        assert_eq!(stats.sample_days, 25);
        assert_eq!(stats.latest_short_pct, Some(64.0));
    }
}
