//! Studentized range distribution (Tukey HSD, Games-Howell).

use crate::dist::{norm_cdf, norm_pdf};
use crate::optimize::bisect;
use statrs::function::gamma::ln_gamma;

// 16-point Gauss-Legendre nodes and weights (positive half).
const NODES: [f64; 8] = [
    0.0950125098376374, 0.2816035507792589, 0.4580167776572274, 0.6178762444026438,
    0.7554044083550030, 0.8656312023878318, 0.9445750230732326, 0.9894009349916499,
];
const WEIGHTS: [f64; 8] = [
    0.1894506104550685, 0.1826034150449236, 0.1691565193950025, 0.1495959888165767,
    0.1246289712555339, 0.0951585116824928, 0.0622535239386479, 0.0271524594117541,
];

pub(crate) fn integrate(f: impl Fn(f64) -> f64, a: f64, b: f64, panels: usize) -> f64 {
    let h = (b - a) / panels as f64;
    (0..panels)
        .map(|p| {
            let mid = a + (p as f64 + 0.5) * h;
            let half = 0.5 * h;
            NODES
                .iter()
                .zip(&WEIGHTS)
                .map(|(x, w)| w * (f(mid - half * x) + f(mid + half * x)))
                .sum::<f64>()
                * half
        })
        .sum()
}

/// CDF of the range of `k` standard normal variates.
fn range_cdf(w: f64, k: f64) -> f64 {
    if w <= 0.0 {
        return 0.0;
    }
    k * integrate(
        |z| norm_pdf(z) * (norm_cdf(z) - norm_cdf(z - w)).max(0.0).powf(k - 1.0),
        -8.0,
        8.0,
        8,
    )
}

/// `P(Q > q)` for `k` groups and `df` degrees of freedom.
pub fn studentized_range_sf(q: f64, k: usize, df: f64) -> f64 {
    if !q.is_finite() || q <= 0.0 {
        return if q.is_nan() { f64::NAN } else if q > 0.0 { 0.0 } else { 1.0 };
    }
    let k = k as f64;
    if df > 20_000.0 {
        return (1.0 - range_cdf(q, k)).clamp(0.0, 1.0);
    }
    let half = df / 2.0;
    let log_c = 2f64.ln() + half * half.ln() - ln_gamma(half);
    let spread = 8.0 / df.sqrt();
    let cdf = integrate(
        |s| {
            if s <= 0.0 {
                return 0.0;
            }
            (log_c + (df - 1.0) * s.ln() - half * s * s).exp() * range_cdf(q * s, k)
        },
        (1.0 - spread).max(0.0),
        1.0 + spread,
        8,
    );
    (1.0 - cdf).clamp(0.0, 1.0)
}

/// Upper `alpha` critical value.
pub fn studentized_range_critical(alpha: f64, k: usize, df: f64) -> f64 {
    let mut hi = 8.0;
    while studentized_range_sf(hi, k, df) > alpha && hi < 1e4 {
        hi *= 2.0;
    }
    bisect(|q| studentized_range_sf(q, k, df) - alpha, 0.0, hi, 40)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_critical_values() {
        // Standard tables: q(0.05; 3, 10) = 3.877, q(0.05; 4, 20) = 3.958, q(0.01; 3, 15) = 4.836.
        for (alpha, k, df, q) in [(0.05, 3, 10.0, 3.877), (0.05, 4, 20.0, 3.958), (0.01, 3, 15.0, 4.836)] {
            assert!((studentized_range_critical(alpha, k, df) - q).abs() < 1.5e-3, "k={k} df={df}");
        }
    }

    #[test]
    fn two_groups_match_student_t() {
        // For k = 2, Q = sqrt(2) |t|.
        let p = studentized_range_sf(2.0 * 2f64.sqrt(), 2, 10.0);
        assert!((p - crate::dist::t_two_sided(2.0, 10.0)).abs() < 1e-7);
    }
}
