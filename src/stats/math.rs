use chrono::NaiveDate;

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
        if (*v - target).abs() <= 1e-12 {
            equal += 1;
        } else if *v < target {
            less += 1;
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

/// Rolling `window`-day arithmetic means over an ordered series.
pub fn rolling_means(values: &[f64], window: usize) -> Vec<f64> {
    if window == 0 || values.len() < window {
        return Vec::new();
    }
    values
        .windows(window)
        .filter(|w| w.iter().all(|v| v.is_finite()))
        .map(|w| w.iter().sum::<f64>() / window as f64)
        .collect()
}

/// Rolling means over dated observations, rejecting duplicate, invalid, or overly distant dates.
pub fn rolling_dated_means(values: &[(&str, f64)], window: usize, max_gap_days: i64) -> Vec<f64> {
    if window == 0 || values.len() < window {
        return Vec::new();
    }
    values
        .windows(window)
        .filter_map(|window_values| {
            let mut previous = None;
            for (date, value) in window_values {
                if !value.is_finite() {
                    return None;
                }
                let current = NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
                if previous.is_some_and(|prev: NaiveDate| {
                    let gap = (current - prev).num_days();
                    gap <= 0 || gap > max_gap_days
                }) {
                    return None;
                }
                previous = Some(current);
            }
            mean(
                &window_values
                    .iter()
                    .map(|(_, value)| *value)
                    .collect::<Vec<_>>(),
            )
        })
        .collect()
}

pub fn round2(v: f64) -> f64 {
    let r = (v * 100.0).round() / 100.0;
    if r == 0.0 { 0.0 } else { r }
}

pub fn round4(v: f64) -> f64 {
    let r = (v * 10000.0).round() / 10000.0;
    if r == 0.0 { 0.0 } else { r }
}
