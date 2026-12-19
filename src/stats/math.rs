use chrono::NaiveDate;

fn median_in_place(clean: &mut [f64]) -> Option<f64> {
    let n = clean.len();
    if n == 0 {
        return None;
    }
    let cmp = |a: &f64, b: &f64| a.total_cmp(b);
    let mid = n / 2;
    let (left, upper_ref, _) = clean.select_nth_unstable_by(mid, cmp);
    let upper = *upper_ref;
    if n % 2 == 1 {
        Some(upper)
    } else {
        let lower = left.iter().copied().max_by(cmp).unwrap_or(upper);
        Some((lower + upper) / 2.0)
    }
}

/// Computes empirical median of a non-empty slice of finite f64 values.
#[must_use]
pub fn median(values: &[f64]) -> Option<f64> {
    let mut clean: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    median_in_place(&mut clean)
}

/// Computes empirical percentile rank (`0.0..=100.0`) of `target` within `series`
/// using the mid-rank formula: `(count_less + 0.5 * count_equal) / n * 100`.
#[must_use]
pub fn empirical_percentile(series: &[f64], target: f64) -> Option<f64> {
    if !target.is_finite() {
        return None;
    }
    let mut count = 0usize;
    let mut less = 0usize;
    let mut equal = 0usize;
    for &v in series {
        if !v.is_finite() {
            continue;
        }
        count += 1;
        let tol = 1e-12_f64.max(1e-12 * target.abs().max(v.abs()));
        if (v - target).abs() <= tol {
            equal += 1;
        } else if v < target {
            less += 1;
        }
    }
    if count == 0 {
        return None;
    }
    let rank = (less as f64 + 0.5 * equal as f64) / (count as f64) * 100.0;
    Some(round2(rank.clamp(0.0, 100.0)))
}

#[must_use]
pub fn mean(values: &[f64]) -> Option<f64> {
    let mut sum = 0.0;
    let mut count = 0usize;
    for &v in values {
        if v.is_finite() {
            sum += v;
            count += 1;
        }
    }
    (count > 0).then(|| sum / count as f64)
}

/// Rolling means over dated observations, rejecting duplicate, invalid, or overly distant dates.
#[must_use]
pub fn rolling_dated_means(values: &[(&str, f64)], window: usize, max_gap_days: i64) -> Vec<f64> {
    if window == 0 || values.len() < window {
        return Vec::new();
    }
    let parsed: Vec<Option<(NaiveDate, f64)>> = values
        .iter()
        .map(|(date, value)| {
            if !value.is_finite() {
                return None;
            }
            NaiveDate::parse_from_str(date, "%Y-%m-%d")
                .ok()
                .map(|d| (d, *value))
        })
        .collect();

    let mut out = Vec::with_capacity(values.len() + 1 - window);
    let mut run = 0usize;
    let mut prev_date: Option<NaiveDate> = None;
    for (idx, item) in parsed.iter().enumerate() {
        match item {
            Some((d, _)) => {
                let contiguous = prev_date.is_some_and(|prev| {
                    let gap = (*d - prev).num_days();
                    gap > 0 && gap <= max_gap_days
                });
                run = if contiguous { run + 1 } else { 1 };
                prev_date = Some(*d);
                if run >= window {
                    let sum: f64 = parsed[idx + 1 - window..=idx]
                        .iter()
                        .filter_map(|p| p.map(|(_, v)| v))
                        .sum();
                    out.push(sum / window as f64);
                }
            }
            None => {
                run = 0;
                prev_date = None;
            }
        }
    }
    out
}

/// Finds the strictly earlier entry (`*d < latest_date`) closest to `latest_date - days_ago`,
/// within `tolerance_days` inclusive, filtered by `accept`.
pub(crate) fn nearest_prior_by_date<T>(
    sorted: &[(NaiveDate, T)],
    latest_date: NaiveDate,
    days_ago: i64,
    tolerance_days: i64,
    accept: impl Fn(&T) -> bool,
) -> Option<(NaiveDate, &T)> {
    let target = latest_date - chrono::Duration::days(days_ago);
    sorted
        .iter()
        .filter(|(d, v)| *d < latest_date && accept(v))
        .filter_map(|(d, v)| {
            let diff = (*d - target).num_days().abs();
            (diff <= tolerance_days).then_some((diff, *d, v))
        })
        .min_by_key(|(diff, ..)| *diff)
        .map(|(_, d, v)| (d, v))
}

/// Returns non-overlapping byte spans `(start, end)` where `phrase` occurs on word boundaries.
pub(crate) fn find_word_spans(haystack: &str, phrase: &str) -> Vec<(usize, usize)> {
    if phrase.is_empty() || haystack.len() < phrase.len() {
        return Vec::new();
    }
    let mut spans = Vec::new();
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(phrase) {
        let abs = start + rel;
        let end = abs + phrase.len();
        let left_ok = abs == 0
            || !haystack[..abs]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric);
        let right_ok = end == haystack.len()
            || !haystack[end..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric);
        if left_ok && right_ok {
            spans.push((abs, end));
            start = end;
        } else {
            start = abs + haystack[abs..].chars().next().map_or(1, char::len_utf8);
        }
    }
    spans
}

fn contains_word_inner(haystack: &str, pat: &str, prefix_only: bool) -> bool {
    if pat.is_empty() || haystack.len() < pat.len() {
        return false;
    }
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(pat) {
        let abs = start + rel;
        let end = abs + pat.len();
        let left_ok = abs == 0
            || !haystack[..abs]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric);
        let right_ok = prefix_only
            || end == haystack.len()
            || !haystack[end..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric);
        if left_ok && right_ok {
            return true;
        }
        start = abs + haystack[abs..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

pub(crate) fn contains_word(haystack: &str, phrase: &str) -> bool {
    contains_word_inner(haystack, phrase, false)
}

pub(crate) fn contains_word_pattern(haystack: &str, raw_pattern: &str) -> bool {
    let (pat, prefix_only) = match raw_pattern.strip_suffix('*') {
        Some(p) => (p, true),
        None => (raw_pattern, false),
    };
    contains_word_inner(haystack, pat, prefix_only)
}

pub(crate) fn contains_any_word_pattern(haystack: &str, patterns: &[&str]) -> bool {
    patterns
        .iter()
        .any(|pat| contains_word_pattern(haystack, pat))
}

/// Bisection root of a monotone-increasing `f` on `[lo, hi]` where `f(lo) <= 0 <= f(hi)`.
/// Returns `None` when the sign change is absent or the function is non-finite at an endpoint.
pub fn bisect_monotone(f: impl Fn(f64) -> f64, lo: f64, hi: f64) -> Option<f64> {
    if !lo.is_finite() || !hi.is_finite() || lo > hi {
        return None;
    }
    let mut lo = lo;
    let mut hi = hi;
    let mut f_lo = f(lo);
    let mut f_hi = f(hi);
    if !f_lo.is_finite() || !f_hi.is_finite() || f_lo > 0.0 || f_hi < 0.0 {
        return None;
    }
    if f_lo == 0.0 {
        return Some(lo);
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
        if hi - lo <= 1e-12_f64.max(1e-12 * lo.abs().max(hi.abs())) {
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

#[must_use]
pub fn round1(v: f64) -> f64 {
    let r = (v * 10.0).round() / 10.0;
    if r == 0.0 { 0.0 } else { r }
}

#[must_use]
pub fn round2(v: f64) -> f64 {
    let r = (v * 100.0).round() / 100.0;
    if r == 0.0 { 0.0 } else { r }
}

#[must_use]
pub(super) fn round3(v: f64) -> f64 {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

#[must_use]
pub fn round4(v: f64) -> f64 {
    let r = (v * 10000.0).round() / 10000.0;
    if r == 0.0 { 0.0 } else { r }
}

/// Returns the maximum mid-rank percentile achievable when tying with the largest observation
/// in a finite sample of size `n`: `(n - 0.5) / n * 100`.
#[must_use]
pub fn max_achievable_mid_rank_percentile(n: usize) -> Option<f64> {
    if n == 0 {
        return None;
    }
    let nf = n as f64;
    Some(((nf - 0.5) / nf) * 100.0)
}

/// Returns the minimum mid-rank percentile achievable when tying with the smallest observation
/// in a finite sample of size `n`: `0.5 / n * 100`.
#[must_use]
pub fn min_achievable_mid_rank_percentile(n: usize) -> Option<f64> {
    if n == 0 {
        return None;
    }
    let nf = n as f64;
    Some((0.5 / nf) * 100.0)
}

/// Verifies that an upper-tail `percentile_threshold` is strictly mathematically reachable
/// by mid-rank empirical percentiles at sample guard `min_sample_guard`.
#[must_use]
pub fn is_percentile_guard_feasible(min_sample_guard: usize, percentile_threshold: f64) -> bool {
    percentile_threshold.is_finite()
        && max_achievable_mid_rank_percentile(min_sample_guard)
            .is_some_and(|max_p| max_p > percentile_threshold)
}

#[must_use]
pub fn std_dev_sample(values: &[f64]) -> Option<f64> {
    if values.len() < 2 || values.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let mu = mean(values)?;
    let n = (values.len() - 1) as f64;
    let var = values
        .iter()
        .map(|&v| {
            let d = v - mu;
            d * d
        })
        .sum::<f64>()
        / n;
    (var.is_finite() && var >= 0.0).then(|| var.sqrt())
}

#[must_use]
pub fn standard_z_score(series: &[f64], value: f64) -> Option<f64> {
    if !value.is_finite() {
        return None;
    }
    let mu = mean(series)?;
    let sd = std_dev_sample(series)?;
    if !sd.is_finite() || sd <= 1e-12 {
        return None;
    }
    let z = (value - mu) / sd;
    z.is_finite().then_some(z)
}

#[must_use]
pub fn standard_log_z(series: &[f64], value: f64) -> Option<f64> {
    let valid = |v: f64| v.is_finite() && v > -1.0;
    if !valid(value) || !series.iter().copied().all(valid) {
        return None;
    }
    let transformed: Vec<f64> = series.iter().map(|v| v.ln_1p()).collect();
    standard_z_score(&transformed, value.ln_1p())
}

pub(crate) fn iglewicz_zero_mad_z(abs_devs: &[f64], signed_diff: f64) -> Option<f64> {
    if abs_devs.is_empty() {
        return None;
    }
    let mean_ad = abs_devs.iter().sum::<f64>() / abs_devs.len() as f64;
    let scale = (1.2533 * mean_ad).max(0.25);
    let z = signed_diff / scale;
    z.is_finite().then_some(z)
}

#[derive(Clone, Copy)]
enum ZeroMadPolicy {
    ReturnNone,
    IglewiczFallback,
}

fn log_mad_z_inner(series: &[f64], value: f64, zero_mad: ZeroMadPolicy) -> Option<f64> {
    // ln(1 + x) is undefined for x <= -1: reject corrupt inputs up front
    // instead of leaking NaN or silently shrinking the median basis.
    let valid = |v: f64| v.is_finite() && v > -1.0;
    if !valid(value) || !series.iter().copied().all(valid) {
        return None;
    }
    let mut buf: Vec<f64> = series.iter().map(|v| v.ln_1p()).collect();
    let med = median_in_place(&mut buf)?;
    for v in &mut buf {
        *v = (*v - med).abs();
    }
    let mad = median_in_place(&mut buf)?;
    let diff = value.ln_1p() - med;
    if !mad.is_finite() || mad <= 1e-9 {
        match zero_mad {
            ZeroMadPolicy::ReturnNone => None,
            ZeroMadPolicy::IglewiczFallback => iglewicz_zero_mad_z(&buf, diff),
        }
    } else {
        // Floor the log-scale MAD sigma at 0.05 to prevent heavy-tie/bimodal flat halves
        // from collapsing MAD toward zero and producing extreme robust z-scores.
        let scale = (1.4826 * mad).max(0.05);
        let z = diff / scale;
        z.is_finite().then_some(z)
    }
}

pub(crate) fn log_mad_z_with_fallback(series: &[f64], value: f64) -> Option<f64> {
    log_mad_z_inner(series, value, ZeroMadPolicy::IglewiczFallback)
}

#[must_use]
pub fn log_mad_z(series: &[f64], value: f64) -> Option<f64> {
    log_mad_z_inner(series, value, ZeroMadPolicy::ReturnNone)
}

#[cfg(test)]
mod tests {
    use super::{log_mad_z, log_mad_z_with_fallback};

    #[test]
    fn log_mad_z_rejects_inputs_where_ln1p_is_undefined() {
        // ln(1 + x) is undefined for x <= -1: corrupt inputs must yield None,
        // never a Some(NaN) z-score or a silently shrunken median basis.
        assert_eq!(log_mad_z(&[1.0, 2.0, 3.0], -2.0), None);
        assert_eq!(log_mad_z(&[1.0, 2.0, 3.0], -1.0), None);
        assert!(log_mad_z(&[1.0, 2.0, 3.0], f64::NAN).is_none());
        assert_eq!(
            log_mad_z(&[1.0, -2.0, 3.0], 2.0),
            None,
            "a series element <= -1 corrupts the whole median basis"
        );
        // Valid inputs still compute.
        assert!(log_mad_z(&[1.0, 2.0, 3.0], 5.0).is_some());
    }

    #[test]
    fn log_mad_z_with_fallback_handles_zero_mad_and_invalid_inputs() {
        let sparse = [0.0, 0.0, 0.0, 0.0, 10.0];
        assert_eq!(log_mad_z(&sparse, 50.0), None);

        let mean_ad = 10.0_f64.ln_1p() / 5.0;
        let expected = 50.0_f64.ln_1p() / (1.2533 * mean_ad).max(0.25);
        let actual = log_mad_z_with_fallback(&sparse, 50.0).expect("fallback computes");
        assert!((actual - expected).abs() < 1e-12, "{actual} vs {expected}");

        assert_eq!(log_mad_z_with_fallback(&sparse, -1.0), None);
        assert_eq!(log_mad_z_with_fallback(&sparse, f64::NAN), None);
    }

    #[test]
    fn word_boundary_helpers_handle_overlapping_matches_and_wildcards() {
        use super::{contains_word, contains_word_pattern, find_word_spans};

        assert_eq!(find_word_spans("xa a a", "a a"), vec![(3, 6)]);
        assert!(contains_word("xa a a", "a a"));
        assert_eq!(find_word_spans("éa a a", "a a"), vec![(4, 7)]);
        assert!(!contains_word("foo", "foo*"));
        assert!(!contains_word("foobar", "foo*"));
        assert!(contains_word("foo*", "foo*"));
        assert!(contains_word_pattern("foobar", "foo*"));
        assert!(!contains_word_pattern("xfoobar", "foo*"));
    }
}
