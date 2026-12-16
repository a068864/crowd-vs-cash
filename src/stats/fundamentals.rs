use chrono::{DateTime, Duration, NaiveDate, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::db::repo::{
    AnalystRecommendationRecord, EarningsRecord, MarketQuoteRecord, SecXbrlQuarterRecord,
};

use super::{
    ANALYST_CROWDED_BUY_PCT, ANALYST_CROWDED_SELL_HOLD_PCT, ANALYST_MIN_COUNT, AnalystCrowding,
    CompactTable, MetricNullReason, MetricStatus, ShareClassAlignment, round2, round4,
};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Latest cached market price quote.")]
pub struct MarketQuoteStats {
    #[schemars(description = "Hygiene status: ok or missing.")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "ISO-8601 UTC timestamp of the market quote.")]
    pub as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Quote provider identifier (e.g. 'finnhub').")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Last traded price (USD).")]
    pub price_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Session price change vs. previous close (USD).")]
    pub change_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Session percentage price change vs. previous close (%).")]
    pub change_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Session intraday high price (USD).")]
    pub high_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Session intraday low price (USD).")]
    pub low_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Session opening price (USD).")]
    pub open_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Previous trading session closing price (USD).")]
    pub prev_close_usd: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Sell-side Wall Street recommendation consensus (professional consensus, not skin-in-the-game)."
)]
pub struct AnalystRatingStats {
    #[schemars(description = "Hygiene status: ok, thin (<5 analysts), or missing.")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Latest ISO month/date (YYYY-MM-DD) of sell-side recommendation distribution."
    )]
    pub as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Number of Strong Buy recommendations.")]
    pub strong_buy: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Number of Buy recommendations.")]
    pub buy: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Number of Hold recommendations.")]
    pub hold: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Number of Sell recommendations.")]
    pub sell: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Number of Strong Sell recommendations.")]
    pub strong_sell: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Total covering sell-side analysts.")]
    pub total_analysts: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Share of covering analysts rating Strong Buy or Buy (0..100%).")]
    pub buy_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Share of covering analysts rating Sell or Strong Sell (0..100%).")]
    pub sell_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Month-over-month change in buy_pct (percentage points).")]
    pub buy_pct_delta_1m_pp: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Number of monthly consensus snapshots stored.")]
    pub history_months: Option<usize>,
    #[serde(default)]
    #[schemars(description = "Sell-side analyst consensus crowding classification.")]
    pub crowding: AnalystCrowding,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(description = "Next scheduled earnings release date and consensus estimates.")]
pub struct UpcomingEarningsSummary {
    #[schemars(description = "Scheduled ISO release date (YYYY-MM-DD).")]
    pub date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Release session timing ('bmo', 'amc', or 'dmh').")]
    pub hour: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Fiscal quarter number (1..4).")]
    pub quarter: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Fiscal year.")]
    pub year: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Consensus EPS estimate (USD/share).")]
    pub eps_estimate_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Consensus revenue estimate (USD).")]
    pub revenue_estimate_usd: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Upcoming earnings expectations and recent quarterly EPS surprise track record."
)]
pub struct EarningsStats {
    #[schemars(description = "Hygiene status: ok or missing.")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "ISO date (YYYY-MM-DD) when cached earnings expectations/surprises were last updated."
    )]
    pub as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Next upcoming scheduled earnings release and consensus estimates.")]
    pub upcoming: Option<UpcomingEarningsSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Count of EPS beats across the last up to 4 reported quarters.")]
    pub beats_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Count of EPS misses across the last up to 4 reported quarters.")]
    pub misses_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Compact table of up to 4 recent EPS surprises.")]
    pub recent_surprises: Option<CompactTable>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Primary SEC EDGAR XBRL reported GAAP/IFRS quarterly and annual revenue and diluted EPS actuals."
)]
pub struct SecFundamentalsStats {
    #[schemars(description = "Hygiene status: ok or missing.")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "ISO period-end date (YYYY-MM-DD) of the most recent reported quarterly filing."
    )]
    pub as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Most recent reported single-quarter GAAP/IFRS revenue (USD).")]
    pub latest_quarterly_revenue_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Most recent reported single-quarter GAAP/IFRS diluted EPS (USD/share)."
    )]
    pub latest_quarterly_eps_diluted_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Year-over-year single-quarter revenue growth vs. same fiscal quarter one year prior (%)."
    )]
    pub yoy_revenue_growth_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Compact table of up to 4 recent quarterly periods plus latest annual 10-K/20-F period."
    )]
    pub recent_periods: Option<CompactTable>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Human-readable reporting period basis of the latest SEC fundamentals row."
    )]
    pub latest_period_basis_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Fiscal period of the latest SEC fundamentals row (e.g. Q3, FY).")]
    pub latest_fiscal_period: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "SEC form type of the latest fundamentals row (e.g. 10-Q, 10-K).")]
    pub latest_form_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "ISO filing date (YYYY-MM-DD) of the latest fundamentals row.")]
    pub latest_filed_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Explicit reason why latest quarterly diluted EPS is absent (e.g. missing standalone Q4 diluted shares)."
    )]
    pub eps_diluted_null_reason: Option<MetricNullReason>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Recent material SEC EDGAR filings (8-K decoded item codes, SC 13D/13G, 10-Q/10-K)."
)]
pub struct RecentFilingsStats {
    #[schemars(description = "Hygiene status: ok or missing.")]
    pub status: MetricStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Human-readable explanation when status is not ok.")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "ISO filing date (YYYY-MM-DD) of the most recent material SEC filing."
    )]
    pub as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Stable identifier of the latest cached 10-Q or 10-Q/A filing.")]
    pub latest_10q_accession: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Stable identifier of the latest cached 10-K or 10-K/A filing.")]
    pub latest_10k_accession: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Compact table of recent material SEC filings (`date`, `summary`, `url`) with nullable original EDGAR document URLs."
    )]
    pub items: Option<CompactTable>,
}

pub fn compute_quote_stats(rec: Option<&MarketQuoteRecord>) -> MarketQuoteStats {
    let Some(rec) = rec else {
        return MarketQuoteStats {
            status: MetricStatus::Missing,
            reason: Some("no cached market quote (configure FINNHUB_API_KEY)".to_string()),
            as_of: None,
            source: None,
            price_usd: None,
            change_usd: None,
            change_pct: None,
            high_usd: None,
            low_usd: None,
            open_usd: None,
            prev_close_usd: None,
        };
    };

    let as_of = rec
        .quote_ts
        .or(Some(rec.updated_at))
        .and_then(|ts| DateTime::from_timestamp(ts, 0))
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string());

    if !rec.price.is_finite() || rec.price <= 0.0 {
        return MarketQuoteStats {
            status: MetricStatus::Suspect,
            reason: Some("cached market quote price is non-positive or non-finite".to_string()),
            as_of,
            source: Some(rec.source.clone()),
            price_usd: None,
            change_usd: None,
            change_pct: None,
            high_usd: None,
            low_usd: None,
            open_usd: None,
            prev_close_usd: None,
        };
    }

    MarketQuoteStats {
        status: MetricStatus::Ok,
        reason: None,
        as_of,
        source: Some(rec.source.clone()),
        price_usd: Some(round2(rec.price)),
        change_usd: rec.change.filter(|v| v.is_finite()).map(round2),
        change_pct: rec.change_pct.filter(|v| v.is_finite()).map(round2),
        high_usd: rec.high.filter(|v| v.is_finite()).map(round2),
        low_usd: rec.low.filter(|v| v.is_finite()).map(round2),
        open_usd: rec.open.filter(|v| v.is_finite()).map(round2),
        prev_close_usd: rec.prev_close.filter(|v| v.is_finite()).map(round2),
    }
}

#[must_use]
pub fn compute_analyst_rating_stats(rows: &[AnalystRecommendationRecord]) -> AnalystRatingStats {
    let mut ordered: Vec<&AnalystRecommendationRecord> = rows.iter().collect();
    ordered.sort_by(|a, b| b.period.cmp(&a.period));
    let Some(latest) = ordered.first().copied() else {
        return AnalystRatingStats {
            status: MetricStatus::Missing,
            reason: Some("no Finnhub analyst recommendations cached".to_string()),
            as_of: None,
            strong_buy: None,
            buy: None,
            hold: None,
            sell: None,
            strong_sell: None,
            total_analysts: None,
            buy_pct: None,
            sell_pct: None,
            buy_pct_delta_1m_pp: None,
            history_months: None,
            crowding: AnalystCrowding::Unrated,
        };
    };

    let total = latest.strong_buy + latest.buy + latest.hold + latest.sell + latest.strong_sell;
    if total <= 0
        || latest.strong_buy < 0
        || latest.buy < 0
        || latest.hold < 0
        || latest.sell < 0
        || latest.strong_sell < 0
    {
        return AnalystRatingStats {
            status: MetricStatus::Missing,
            reason: Some("analyst recommendation counts are zero".to_string()),
            as_of: Some(latest.period.clone()),
            strong_buy: None,
            buy: None,
            hold: None,
            sell: None,
            strong_sell: None,
            total_analysts: Some(0),
            buy_pct: None,
            sell_pct: None,
            buy_pct_delta_1m_pp: None,
            history_months: Some(rows.len()),
            crowding: AnalystCrowding::Unrated,
        };
    }

    let buy_pct = ((latest.strong_buy + latest.buy) as f64 / total as f64) * 100.0;
    let sell_pct = ((latest.sell + latest.strong_sell) as f64 / total as f64) * 100.0;
    let buy_pct_delta_1m_pp = NaiveDate::parse_from_str(&latest.period, "%Y-%m-%d")
        .ok()
        .and_then(|cur_dt| {
            let prev = ordered.iter().skip(1).find(|p| {
                NaiveDate::parse_from_str(&p.period, "%Y-%m-%d")
                    .ok()
                    .is_some_and(|prev_dt| (20..=45).contains(&(cur_dt - prev_dt).num_days()))
            })?;
            let pt = prev.strong_buy + prev.buy + prev.hold + prev.sell + prev.strong_sell;
            if pt > 0 && prev.strong_buy >= 0 && prev.buy >= 0 {
                let prev_pct = ((prev.strong_buy + prev.buy) as f64 / pt as f64) * 100.0;
                Some(round2(buy_pct - prev_pct))
            } else {
                None
            }
        });

    let (status, reason) = if total < ANALYST_MIN_COUNT {
        (
            MetricStatus::Thin,
            Some(format!(
                "total_analysts ({total}) below {ANALYST_MIN_COUNT}-analyst guard"
            )),
        )
    } else {
        (MetricStatus::Ok, None)
    };

    let buy_pct_rounded = round2(buy_pct);
    let crowding = if status != MetricStatus::Ok {
        AnalystCrowding::Unrated
    } else if buy_pct_rounded >= ANALYST_CROWDED_BUY_PCT {
        AnalystCrowding::CrowdedBuy
    } else if buy_pct_rounded <= ANALYST_CROWDED_SELL_HOLD_PCT {
        AnalystCrowding::CrowdedSellHold
    } else {
        AnalystCrowding::Neutral
    };
    AnalystRatingStats {
        status,
        reason,
        as_of: Some(latest.period.clone()),
        strong_buy: Some(latest.strong_buy),
        buy: Some(latest.buy),
        hold: Some(latest.hold),
        sell: Some(latest.sell),
        strong_sell: Some(latest.strong_sell),
        total_analysts: Some(total),
        buy_pct: Some(buy_pct_rounded),
        sell_pct: Some(round2(sell_pct)),
        buy_pct_delta_1m_pp,
        history_months: Some(rows.len()),
        crowding,
    }
}

/// `as_of_date` pins the reference date for the upcoming-earnings filter;
/// `None` falls back to the wall clock (UTC-5).
#[must_use]
pub fn compute_earnings_stats(rows: &[EarningsRecord], as_of_date: Option<&str>) -> EarningsStats {
    compute_earnings_stats_with_alignment(rows, as_of_date, ShareClassAlignment::Aligned)
}

/// Computes earnings expectations and recent surprise history while quarantining
/// vendor per-share EPS values when Finnhub per-share anchors diverge from the quoted share class.
#[must_use]
pub fn compute_earnings_stats_with_alignment(
    rows: &[EarningsRecord],
    as_of_date: Option<&str>,
    alignment: ShareClassAlignment,
) -> EarningsStats {
    if rows.is_empty() {
        return EarningsStats {
            status: MetricStatus::Missing,
            reason: Some("no Finnhub earnings data cached".to_string()),
            as_of: None,
            upcoming: None,
            beats_count: None,
            misses_count: None,
            recent_surprises: None,
        };
    }

    // Use UTC-5 (US Eastern standard) so same-day US `amc` releases stay visible past 00:00 UTC.
    let today = as_of_date
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            (Utc::now() - Duration::hours(5))
                .format("%Y-%m-%d")
                .to_string()
        });

    let upcoming = rows
        .iter()
        .filter(|r| r.record_type == "upcoming" && r.period.as_str() >= today.as_str())
        .min_by(|a, b| a.period.cmp(&b.period))
        .map(|r| UpcomingEarningsSummary {
            date: r.period.clone(),
            hour: r.hour.clone(),
            quarter: r.quarter,
            year: r.year,
            eps_estimate_usd: r.estimate_eps.filter(|v| v.is_finite()).map(round4),
            revenue_estimate_usd: r.revenue_estimate.filter(|v| v.is_finite()).map(round2),
        });

    let mut surprises: Vec<&EarningsRecord> = rows
        .iter()
        .filter(|r| r.record_type == "surprise")
        .collect();
    surprises.sort_by(|a, b| b.period.cmp(&a.period));
    surprises.truncate(4);

    let mut beats_count = 0usize;
    let mut misses_count = 0usize;
    let mut scored_surprises = 0usize;
    let surprise_rows: Vec<Vec<Value>> = surprises
        .iter()
        .map(|r| {
            let actual = r.actual_eps.filter(|v| v.is_finite());
            let estimate = r.estimate_eps.filter(|v| v.is_finite());
            // Prefer authoritative `actual - estimate` whenever both legs exist so sign & beat/miss
            // counts always agree with reported actual/estimate EPS.
            let derived_surprise = actual
                .zip(estimate)
                .map(|(a, e)| a - e)
                .or_else(|| r.surprise.filter(|v| v.is_finite()));
            // Institutional convention: `(actual - estimate) / |estimate| * 100` so beats on
            // negative EPS estimates remain positive; null when |estimate| < $0.01.
            let derived_surprise_pct = match (actual, estimate) {
                (Some(a), Some(e)) => (e.abs() >= 0.01).then(|| ((a - e) / e.abs()) * 100.0),
                _ => r.surprise_pct.filter(|v| v.is_finite()),
            };
            if let Some(s) = derived_surprise {
                scored_surprises += 1;
                if s > 1e-6 {
                    beats_count += 1;
                } else if s < -1e-6 {
                    misses_count += 1;
                }
            }
            vec![
                json!(r.period),
                json!(r.quarter),
                json!(r.year),
                json!(actual.map(round4)),
                json!(estimate.map(round4)),
                json!(derived_surprise.map(round4)),
                json!(derived_surprise_pct.map(round2)),
            ]
        })
        .collect();

    if upcoming.is_none() && surprise_rows.is_empty() {
        return EarningsStats {
            status: MetricStatus::Missing,
            reason: Some("no upcoming or historical earnings rows".to_string()),
            as_of: None,
            upcoming: None,
            beats_count: None,
            misses_count: None,
            recent_surprises: None,
        };
    }

    // Use updated_at date if present (>0), avoiding future fiscal-quarter-end dates in Finnhub payloads
    let as_of = rows
        .iter()
        .map(|r| r.updated_at)
        .filter(|ts| *ts > 0)
        .max()
        .and_then(|ts| DateTime::from_timestamp(ts, 0))
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .or_else(|| {
            surprises
                .first()
                .map(|s| s.period.clone())
                .or_else(|| upcoming.as_ref().map(|u| u.date.clone()))
        });

    let recent_surprises = if surprise_rows.is_empty() {
        None
    } else {
        Some(CompactTable::new(
            &[
                "period",
                "quarter",
                "year",
                "actual_eps_usd",
                "estimate_eps_usd",
                "surprise_usd",
                "surprise_pct",
            ],
            surprise_rows,
        ))
    };

    let mut stats = EarningsStats {
        status: MetricStatus::Ok,
        reason: None,
        as_of,
        upcoming,
        beats_count: (scored_surprises > 0).then_some(beats_count),
        misses_count: (scored_surprises > 0).then_some(misses_count),
        recent_surprises,
    };
    if alignment.is_vendor_per_share_mismatched() {
        if let Some(ref mut u) = stats.upcoming {
            u.eps_estimate_usd = None;
        }
        stats.beats_count = None;
        stats.misses_count = None;
        stats.recent_surprises = None;
        stats.status = MetricStatus::Thin;
        stats.reason = alignment.reason();
    }
    stats
}

pub fn find_prior_year_period<'a>(
    current: &SecXbrlQuarterRecord,
    candidates: impl IntoIterator<Item = &'a SecXbrlQuarterRecord>,
) -> Option<&'a SecXbrlQuarterRecord> {
    let current_date = NaiveDate::parse_from_str(&current.period_end, "%Y-%m-%d").ok()?;
    candidates.into_iter().find(|candidate| {
        candidate.fiscal_period == current.fiscal_period
            && NaiveDate::parse_from_str(&candidate.period_end, "%Y-%m-%d")
                .is_ok_and(|date| (330..=400).contains(&(current_date - date).num_days()))
    })
}

pub fn compute_sec_fundamentals_stats(rows: &[SecXbrlQuarterRecord]) -> SecFundamentalsStats {
    if rows.is_empty() {
        return SecFundamentalsStats {
            status: MetricStatus::Missing,
            reason: Some("no SEC XBRL quarterly facts cached".to_string()),
            as_of: None,
            latest_quarterly_revenue_usd: None,
            latest_quarterly_eps_diluted_usd: None,
            yoy_revenue_growth_pct: None,
            recent_periods: None,
            latest_period_basis_label: None,
            latest_fiscal_period: None,
            latest_form_type: None,
            latest_filed_date: None,
            eps_diluted_null_reason: None,
        };
    }

    let canon_rows = super::forensics::canonicalize_xbrl_rows(rows);
    let mut quarterly: Vec<&SecXbrlQuarterRecord> = canon_rows
        .iter()
        .filter(|r| r.fiscal_period != "FY")
        .collect();
    quarterly.sort_by(|a, b| b.period_end.cmp(&a.period_end));
    let mut annual: Vec<&SecXbrlQuarterRecord> = canon_rows
        .iter()
        .filter(|r| r.fiscal_period == "FY")
        .collect();
    annual.sort_by(|a, b| b.period_end.cmp(&a.period_end));

    let annual_is_newer = match (annual.first(), quarterly.first()) {
        (Some(fy), Some(q)) => fy.period_end > q.period_end,
        (Some(_), None) => true,
        _ => false,
    };
    let latest_q = if annual_is_newer {
        None
    } else {
        quarterly.first().copied()
    };
    let latest_quarterly_revenue_usd = latest_q
        .and_then(|q| q.revenue_usd.filter(|v| v.is_finite()))
        .map(round2);
    let latest_quarterly_eps_diluted_usd = latest_q
        .and_then(|q| q.eps_diluted.filter(|v| v.is_finite()))
        .map(round4);
    let eps_diluted_null_reason = latest_q.and_then(|q| {
        if latest_quarterly_eps_diluted_usd.is_some() {
            return None;
        }
        let mut missing = Vec::new();
        if q.net_income_usd.is_none_or(|v| !v.is_finite()) {
            missing.push("us-gaap:EarningsPerShareDiluted".to_string());
            missing.push("us-gaap:NetIncomeLoss".to_string());
        }
        if q.diluted_shares.is_none_or(|v| !v.is_finite() || v <= 0.0) {
            missing.push("us-gaap:WeightedAverageNumberOfDilutedSharesOutstanding".to_string());
        }
        if missing.is_empty() {
            missing.push("us-gaap:EarningsPerShareDiluted".to_string());
        }
        Some(MetricNullReason::MissingXbrl {
            missing_inputs: missing,
        })
    });

    let yoy_revenue_growth_pct = latest_q.and_then(|cur| {
        let cur_rev = cur.revenue_usd.filter(|v| v.is_finite() && *v >= 0.0)?;
        let prior = find_prior_year_period(cur, quarterly.iter().skip(1).copied())?;
        let prev_rev = prior.revenue_usd.filter(|v| v.is_finite() && *v > 0.0)?;
        Some(round2(((cur_rev - prev_rev) / prev_rev) * 100.0))
    });

    let mut period_rows: Vec<Vec<Value>> = quarterly
        .into_iter()
        .take(4)
        .map(|r| {
            vec![
                json!(r.period_end),
                json!(r.fiscal_period),
                json!(r.form),
                json!(r.revenue_usd.filter(|v| v.is_finite()).map(round2)),
                json!(r.eps_diluted.filter(|v| v.is_finite()).map(round4)),
                json!(r.filed_date),
            ]
        })
        .collect();

    if let Some(fy) = annual.first() {
        period_rows.push(vec![
            json!(fy.period_end),
            json!(fy.fiscal_period),
            json!(fy.form),
            json!(fy.revenue_usd.filter(|v| v.is_finite()).map(round2)),
            json!(fy.eps_diluted.filter(|v| v.is_finite()).map(round4)),
            json!(fy.filed_date),
        ]);
    }

    let latest_row = if annual_is_newer {
        annual.first().copied()
    } else {
        latest_q.or_else(|| annual.first().copied())
    };
    let as_of = latest_row.map(|r| r.period_end.clone());

    let recent_periods = if period_rows.is_empty() {
        None
    } else {
        Some(CompactTable::new(
            &[
                "period_end",
                "fiscal_period",
                "form",
                "revenue_usd",
                "eps_diluted_usd",
                "filed_date",
            ],
            period_rows,
        ))
    };

    let latest_period_basis_label = latest_row.map(|r| {
        if r.fiscal_period == "FY" {
            "FY (annual)".to_string()
        } else {
            format!("{} (single quarter)", r.fiscal_period)
        }
    });
    let latest_fiscal_period = latest_row.map(|r| r.fiscal_period.clone());
    let latest_form_type = latest_row.map(|r| r.form.clone());
    let latest_filed_date = latest_row.and_then(|r| r.filed_date.clone());

    SecFundamentalsStats {
        status: MetricStatus::Ok,
        reason: None,
        as_of,
        latest_quarterly_revenue_usd,
        latest_quarterly_eps_diluted_usd,
        yoy_revenue_growth_pct,
        recent_periods,
        latest_period_basis_label,
        latest_fiscal_period,
        latest_form_type,
        latest_filed_date,
        eps_diluted_null_reason,
    }
}
