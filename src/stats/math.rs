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
        let tol = 1e-12_f64.max(1e-12 * target.abs().max(v.abs()));
        if (*v - target).abs() <= tol {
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

/// Bisection root of a monotone-increasing `f` on `[lo, hi]` where `f(lo) <= 0 <= f(hi)`.
/// Returns `None` when the sign change is absent or the function is non-finite at an endpoint.
pub fn bisect_monotone(f: impl Fn(f64) -> f64, lo: f64, hi: f64) -> Option<f64> {
    let mut lo = lo;
    let mut hi = hi;
    let mut f_lo = f(lo);
    if !f_lo.is_finite() || !f(hi).is_finite() || f_lo > 0.0 {
        return None;
    }
    if f_lo == 0.0 {
        return Some(lo);
    }
    let mut f_hi = f(hi);
    if f_hi < 0.0 {
        return None;
    }
    if f_hi == 0.0 {
        return Some(hi);
    }
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if mid <= lo || mid >= hi {
            break;
        }
        let f_mid = f(mid);
        if !f_mid.is_finite() {
            return None;
        }
        if f_mid == 0.0 {
            return Some(mid);
        } else if f_mid < 0.0 {
            lo = mid;
            f_lo = f_mid;
        } else {
            hi = mid;
            f_hi = f_mid;
        }
        if hi - lo <= 1e-12_f64.max(1e-12 * hi.abs()) {
            break;
        }
    }
    // Pick the endpoint whose |f| is smallest (closest to a true root).
    if f_lo.abs() <= f_hi.abs() {
        Some(lo)
    } else {
        Some(hi)
    }
}

pub fn round1(v: f64) -> f64 {
    let r = (v * 10.0).round() / 10.0;
    if r == 0.0 { 0.0 } else { r }
}

pub fn round2(v: f64) -> f64 {
    let r = (v * 100.0).round() / 100.0;
    if r == 0.0 { 0.0 } else { r }
}

pub fn round4(v: f64) -> f64 {
    let r = (v * 10000.0).round() / 10000.0;
    if r == 0.0 { 0.0 } else { r }
}

pub fn log_mad_z(series: &[f64], value: f64) -> Option<f64> {
    let logged: Vec<f64> = series.iter().map(|v| v.ln_1p()).collect();
    let med = median(&logged)?;
    let deviations: Vec<f64> = logged.iter().map(|v| (v - med).abs()).collect();
    let mad = median(&deviations)?;
    if !mad.is_finite() || mad <= 0.0 {
        None
    } else {
        Some(0.6745 * (value.ln_1p() - med) / mad)
    }
}
