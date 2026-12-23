//! Comparison of several variances.

use crate::dist::f_sf;
use statrs::function::gamma::{gamma_lr, ln_gamma};

/// Largest over smallest variance of several samples.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct VarianceRatio {
    /// Groups with the largest and the smallest variance.
    pub largest: usize,
    pub smallest: usize,
    pub ratio: f64,
    /// `P(F(n1 - 1, n2 - 1) > ratio)`, as if both groups had been chosen beforehand.
    pub p_simple: f64,
    /// Exact probability of such a ratio between the extremes of all the groups (Hartley).
    pub p_hartley: f64,
}

/// `groups` holds the variance and the degrees of freedom of every sample.
pub fn variance_ratio(groups: &[(f64, f64)]) -> Option<VarianceRatio> {
    if groups.len() < 2 || groups.iter().any(|(v, df)| !v.is_finite() || *df < 1.0) {
        return None;
    }
    let by = |a: &usize, b: &usize| groups[*a].0.total_cmp(&groups[*b].0);
    let largest = (0..groups.len()).max_by(by)?;
    let smallest = (0..groups.len()).min_by(by)?;
    if groups[smallest].0 <= 0.0 {
        return None;
    }
    let ratio = groups[largest].0 / groups[smallest].0;
    let df: Vec<f64> = groups.iter().map(|g| g.1).collect();
    Some(VarianceRatio { largest, smallest, ratio, p_simple: f_sf(ratio, df[largest], df[smallest]), p_hartley: hartley_sf(ratio, &df) })
}

/// Probability that the ratio between the extreme variances of independent
/// normal samples with a common variance exceeds `ratio`.
///
/// Integrates over the smallest variance: the others have to fall between it
/// and `ratio` times it. Valid for unequal degrees of freedom.
pub fn hartley_sf(ratio: f64, df: &[f64]) -> f64 {
    if ratio.is_nan() || df.len() < 2 {
        return f64::NAN;
    }
    if ratio <= 1.0 {
        return 1.0;
    }
    // Equal groups contribute the same integral.
    let mut kinds: Vec<(f64, usize)> = Vec::new();
    for d in df {
        match kinds.iter_mut().find(|k| k.0 == *d) {
            Some(k) => k.1 += 1,
            None => kinds.push((*d, 1)),
        }
    }
    let cdf = |v: f64, x: f64| gamma_lr(v / 2.0, x * v / 2.0);
    let mut inside = 0.0;
    for (v, count) in &kinds {
        let h = v / 2.0;
        let log_c = h * h.ln() - ln_gamma(h);
        // In the logarithm of the variance the density decays fast on both sides.
        let (lo, hi) = (-(80.0 / v).max(12.0 / v.sqrt()), 14.0 / v.sqrt());
        const STEPS: usize = 1200;
        let w = (hi - lo) / STEPS as f64;
        let mut sum = 0.0;
        for i in 0..=STEPS {
            let t = lo + w * i as f64;
            let x = t.exp();
            let density = (log_c + h * t - h * x).exp();
            if density < 1e-18 {
                continue;
            }
            let others: f64 = kinds.iter().map(|(u, m)| {
                let m = m - usize::from(u == v);
                if m == 0 { 1.0 } else { (cdf(*u, ratio * x) - cdf(*u, x)).max(0.0).powi(m as i32) }
            }).product();
            sum += density * others * if i == 0 || i == STEPS { 1.0 } else if i % 2 == 1 { 4.0 } else { 2.0 };
        }
        inside += *count as f64 * sum * w / 3.0;
    }
    (1.0 - inside).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_groups_double_the_tail_of_f() {
        for (r, a) in [(2.5, 9.0), (4.0, 15.0), (1.3, 35.0), (20.0, 2.0)] {
            assert!((hartley_sf(r, &[a, a]) - 2.0 * f_sf(r, a, a)).abs() < 1e-9, "{r} {a}");
        }
        // With different sizes either one may be the largest.
        assert!((hartley_sf(3.0, &[5.0, 12.0]) - f_sf(3.0, 5.0, 12.0) - f_sf(3.0, 12.0, 5.0)).abs() < 1e-9);
    }

    #[test]
    fn published_critical_values() {
        // Hartley's table: three groups and 10 df, 4.85; four and 20, 3.29; five and 9, 7.11.
        for (r, k, v) in [(4.85, 3, 10.0), (3.29, 4, 20.0), (7.11, 5, 9.0)] {
            let own = hartley_sf(r, &vec![v; k]);
            assert!((own - 0.05).abs() < 1.2e-3, "{k} {v}: {own}");
        }
        // Adaptive quadrature with SciPy, also for unequal sizes.
        for (r, df, p) in [(4.85, vec![10.0; 3], 0.049824779), (7.11, vec![9.0; 5], 0.049967897), (2.2, vec![23.0; 3], 0.152590489), (3.0, vec![5.0, 8.0, 12.0], 0.328657384), (2.0, vec![22.0, 23.0, 24.0], 0.232087736)] {
            let own = hartley_sf(r, &df);
            assert!((own - p).abs() < 1e-7, "{df:?}: {own} vs {p}");
        }
    }

    #[test]
    fn finds_the_extremes() {
        let r = variance_ratio(&[(2.0, 10.0), (6.0, 11.0), (1.5, 12.0)]).unwrap();
        assert_eq!((r.largest, r.smallest, r.ratio), (1, 2, 4.0));
        assert!((r.p_simple - f_sf(4.0, 11.0, 12.0)).abs() < 1e-15 && r.p_hartley > 2.0 * r.p_simple);
        assert!(variance_ratio(&[(0.0, 3.0), (1.0, 3.0)]).is_none());
    }
}
