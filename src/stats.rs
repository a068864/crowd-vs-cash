use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::db::repo::{DailyMetricRow, InsiderTxRecord};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WikiStats {
    pub slug: Option<String>,
    pub latest_date: String,
    pub latest_7d_avg: f64,
    pub baseline_90d_median: f64,
    pub ratio_7d_to_90d_median: Option<f64>,
    pub percentile_90d: f64,
    pub sample_days: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GdeltStats {
    pub latest_date: String,
    pub latest_7d_avg_tone: Option<f64>,
    pub tone_percentile_90d: Option<f64>,
    pub latest_7d_avg_vol_share: Option<f64>,
    pub vol_percentile_90d: Option<f64>,
    pub sample_days: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FinraShortStats {
    pub latest_trade_date: String,
    pub avg_10d_short_ratio: f64,
    pub median_90d_short_ratio: f64,
    pub percentile_90d: f64,
    pub latest_short_vol: Option<f64>,
    pub latest_total_vol: Option<f64>,
    pub sample_days: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InsiderTxSummary {
    pub trade_date: String,
    pub insider_name: String,
    pub insider_title: String,
    pub tx_code: String,
    pub shares: f64,
    pub price: f64,
    pub usd_value: f64,
    pub is_10b5_1: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InsiderStats {
    pub buys_count: usize,
    pub buys_usd: f64,
    pub distinct_buyers: usize,
    pub sells_count: usize,
    pub sells_usd: f64,
    pub distinct_sellers: usize,
    pub notable_transactions: Vec<InsiderTxSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkedMarketStats {
    pub venue: String,
    pub external_id: String,
    pub title: String,
    pub relation: String,
    pub yes_prob: Option<f64>,
    pub delta_24h: Option<f64>,
    pub delta_7d: Option<f64>,
    pub delta_14d: Option<f64>,
    pub volume_usd: Option<f64>,
    pub spread: Option<f64>,
}

/// Computes empirical median of a non-empty slice of finite f64 values.
pub fn median(values: &[f64]) -> Option<f64> {
    let mut clean: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if clean.is_empty() {
        return None;
    }
    clean.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = clean.len();
    if n % 2 == 1 {
        Some(clean[n / 2])
    } else {
        Some((clean[n / 2 - 1] + clean[n / 2]) / 2.0)
    }
}

/// Computes empirical percentile rank (`0.0..=100.0`) of `target` within `series`
/// using the mid-rank formula: `(count_less + 0.5 * count_equal) / n * 100`.
pub fn empirical_percentile(series: &[f64], target: f64) -> Option<f64> {
    let clean: Vec<f64> = series.iter().copied().filter(|v| v.is_finite()).collect();
    if clean.is_empty() || !target.is_finite() {
        return None;
    }
    let mut less = 0usize;
    let mut equal = 0usize;
    for v in &clean {
        if *v < target {
            less += 1;
        } else if (*v - target).abs() <= 1e-12 {
            equal += 1;
        }
    }
    let rank = (less as f64 + 0.5 * equal as f64) / (clean.len() as f64) * 100.0;
    Some(round2(rank.clamp(0.0, 100.0)))
}

pub fn mean(values: &[f64]) -> Option<f64> {
    let clean: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if clean.is_empty() {
        return None;
    }
    Some(clean.iter().sum::<f64>() / clean.len() as f64)
}

pub fn compute_wiki_stats(rows: &[DailyMetricRow], slug: Option<String>) -> Option<WikiStats> {
    let series: Vec<(&str, f64)> = rows
        .iter()
        .filter_map(|r| r.wiki_views.map(|v| (r.trade_date.as_str(), v as f64)))
        .collect();
    if series.is_empty() {
        return None;
    }

    let vals: Vec<f64> = series.iter().map(|(_, v)| *v).collect();
    let tail_n = vals.len().min(7);
    let latest_7d_avg = mean(&vals[vals.len() - tail_n..])?;
    let baseline_90d_median = median(&vals)?;
    let ratio = if baseline_90d_median > 0.0 {
        Some(round2(latest_7d_avg / baseline_90d_median))
    } else {
        None
    };
    let percentile_90d = empirical_percentile(&vals, latest_7d_avg)?;

    Some(WikiStats {
        slug,
        latest_date: series.last()?.0.to_string(),
        latest_7d_avg: round2(latest_7d_avg),
        baseline_90d_median: round2(baseline_90d_median),
        ratio_7d_to_90d_median: ratio,
        percentile_90d,
        sample_days: vals.len(),
    })
}

pub fn compute_gdelt_stats(rows: &[DailyMetricRow]) -> Option<GdeltStats> {
    let tone_series: Vec<(&str, f64)> = rows
        .iter()
        .filter_map(|r| r.gdelt_tone.map(|v| (r.trade_date.as_str(), v)))
        .collect();
    let vol_series: Vec<(&str, f64)> = rows
        .iter()
        .filter_map(|r| r.gdelt_vol_share.map(|v| (r.trade_date.as_str(), v)))
        .collect();

    if tone_series.is_empty() && vol_series.is_empty() {
        return None;
    }

    let latest_date = tone_series
        .last()
        .map(|(d, _)| *d)
        .or_else(|| vol_series.last().map(|(d, _)| *d))?
        .to_string();

    let (latest_7d_avg_tone, tone_percentile_90d) = if !tone_series.is_empty() {
        let vals: Vec<f64> = tone_series.iter().map(|(_, v)| *v).collect();
        let tail_n = vals.len().min(7);
        let avg = mean(&vals[vals.len() - tail_n..]);
        let pct = avg.and_then(|a| empirical_percentile(&vals, a));
        (avg.map(round3), pct)
    } else {
        (None, None)
    };

    let (latest_7d_avg_vol_share, vol_percentile_90d) = if !vol_series.is_empty() {
        let vals: Vec<f64> = vol_series.iter().map(|(_, v)| *v).collect();
        let tail_n = vals.len().min(7);
        let avg = mean(&vals[vals.len() - tail_n..]);
        let pct = avg.and_then(|a| empirical_percentile(&vals, a));
        (avg.map(round4), pct)
    } else {
        (None, None)
    };

    Some(GdeltStats {
        latest_date,
        latest_7d_avg_tone,
        tone_percentile_90d,
        latest_7d_avg_vol_share,
        vol_percentile_90d,
        sample_days: tone_series.len().max(vol_series.len()),
    })
}

pub fn compute_finra_short_stats(rows: &[DailyMetricRow]) -> Option<FinraShortStats> {
    let series: Vec<&DailyMetricRow> = rows
        .iter()
        .filter(|r| r.finra_short_ratio.is_some())
        .collect();
    if series.is_empty() {
        return None;
    }

    let ratios: Vec<f64> = series.iter().filter_map(|r| r.finra_short_ratio).collect();
    let tail_n = ratios.len().min(10);
    let avg_10d = mean(&ratios[ratios.len() - tail_n..])?;
    let med_90d = median(&ratios)?;
    let pct = empirical_percentile(&ratios, avg_10d)?;
    let last = series.last()?;

    Some(FinraShortStats {
        latest_trade_date: last.trade_date.clone(),
        avg_10d_short_ratio: round4(avg_10d),
        median_90d_short_ratio: round4(med_90d),
        percentile_90d: pct,
        latest_short_vol: last.finra_short_vol.map(round2),
        latest_total_vol: last.finra_total_vol.map(round2),
        sample_days: ratios.len(),
    })
}

pub fn compute_insider_stats(txs: &[InsiderTxRecord]) -> InsiderStats {
    let mut buys_count = 0usize;
    let mut buys_usd = 0.0f64;
    let mut buyers: HashSet<String> = HashSet::new();

    let mut sells_count = 0usize;
    let mut sells_usd = 0.0f64;
    let mut sellers: HashSet<String> = HashSet::new();

    for t in txs {
        match t.tx_code.as_str() {
            "P" => {
                buys_count += 1;
                buys_usd += t.usd_value;
                buyers.insert(t.insider_name.to_uppercase());
            }
            "S" => {
                sells_count += 1;
                sells_usd += t.usd_value;
                sellers.insert(t.insider_name.to_uppercase());
            }
            _ => {}
        }
    }

    // Surface top 5 largest open-market transactions (prioritizing open-market buys first if present, then largest USD)
    let mut sorted: Vec<&InsiderTxRecord> = txs.iter().collect();
    sorted.sort_by(|a, b| {
        b.usd_value
            .partial_cmp(&a.usd_value)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let notable_transactions = sorted
        .into_iter()
        .take(5)
        .map(|t| InsiderTxSummary {
            trade_date: t.trade_date.clone(),
            insider_name: t.insider_name.clone(),
            insider_title: t.insider_title.clone(),
            tx_code: t.tx_code.clone(),
            shares: round2(t.shares),
            price: round2(t.price),
            usd_value: round2(t.usd_value),
            is_10b5_1: t.is_10b5_1,
        })
        .collect();

    InsiderStats {
        buys_count,
        buys_usd: round2(buys_usd),
        distinct_buyers: buyers.len(),
        sells_count,
        sells_usd: round2(sells_usd),
        distinct_sellers: sellers.len(),
        notable_transactions,
    }
}

/// Emits purely factual, non-parametric empirical flags from each source's own distribution.
/// Zero cross-signal weights or synthetic composite scores.
pub fn compute_empirical_flags(
    wiki: Option<&WikiStats>,
    gdelt: Option<&GdeltStats>,
    finra: Option<&FinraShortStats>,
    insiders: Option<&InsiderStats>,
    markets: &[LinkedMarketStats],
) -> Vec<String> {
    let mut flags = Vec::new();

    if let Some(w) = wiki {
        if w.sample_days >= 30 && w.percentile_90d >= 90.0 {
            flags.push("wiki_attention_spike".to_string());
        }
    }

    if let Some(g) = gdelt {
        if g.sample_days >= 20 {
            if let Some(vp) = g.vol_percentile_90d {
                if vp >= 90.0 {
                    flags.push("gdelt_coverage_spike".to_string());
                }
            }
            if let Some(tp) = g.tone_percentile_90d {
                if tp >= 90.0 {
                    flags.push("gdelt_tone_top_decile".to_string());
                } else if tp <= 10.0 {
                    flags.push("gdelt_tone_bottom_decile".to_string());
                }
            }
        }
    }

    if let Some(f) = finra {
        if f.sample_days >= 20 {
            if f.percentile_90d >= 90.0 {
                flags.push("finra_short_top_decile".to_string());
            } else if f.percentile_90d <= 10.0 {
                flags.push("finra_short_bottom_decile".to_string());
            }
        }
    }

    if let Some(ins) = insiders {
        if ins.distinct_buyers >= 2 {
            flags.push("insider_cluster_buying".to_string());
        }
        if ins.sells_count >= 3 && ins.buys_count == 0 {
            flags.push("insider_heavy_selling".to_string());
        }
    }

    if markets
        .iter()
        .any(|m| m.delta_7d.map(|d| d.abs() >= 0.10).unwrap_or(false))
    {
        flags.push("odds_sharp_move".to_string());
    }

    flags
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn round4(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}
