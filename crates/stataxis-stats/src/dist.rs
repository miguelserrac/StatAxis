//! Tail probabilities and quantiles of the reference distributions.

use statrs::distribution::{ChiSquared, ContinuousCDF, FisherSnedecor, Gamma, StudentsT};
use statrs::function::erf::{erfc, erfc_inv};
use std::f64::consts::{PI, SQRT_2};

pub fn norm_pdf(z: f64) -> f64 {
    (-0.5 * z * z).exp() / (2.0 * PI).sqrt()
}

pub fn norm_cdf(z: f64) -> f64 {
    0.5 * erfc(-z / SQRT_2)
}

pub fn norm_quantile(p: f64) -> f64 {
    -SQRT_2 * erfc_inv(2.0 * p)
}

/// Two-sided p-value of a standard normal statistic.
pub fn norm_two_sided(z: f64) -> f64 {
    erfc(z.abs() / SQRT_2).min(1.0)
}

pub fn t_cdf(t: f64, df: f64) -> f64 {
    StudentsT::new(0.0, 1.0, df).map_or(f64::NAN, |d| d.cdf(t))
}

pub fn t_two_sided(t: f64, df: f64) -> f64 {
    if t.is_nan() {
        return f64::NAN;
    }
    StudentsT::new(0.0, 1.0, df).map_or(f64::NAN, |d| (2.0 * d.sf(t.abs())).min(1.0))
}

pub fn t_quantile(p: f64, df: f64) -> f64 {
    // The iterative inverse loses precision with many degrees of freedom, and
    // there the expansion around the normal quantile is exact to 11 digits.
    if df > 1e4 && p > 0.0 && p < 1.0 {
        let z = norm_quantile(p);
        let z2 = z * z;
        return z * (1.0 + (z2 + 1.0) / (4.0 * df) + ((5.0 * z2 + 16.0) * z2 + 3.0) / (96.0 * df * df));
    }
    StudentsT::new(0.0, 1.0, df).map_or(f64::NAN, |d| d.inverse_cdf(p))
}

pub fn f_sf(f: f64, d1: f64, d2: f64) -> f64 {
    if f.is_nan() {
        return f64::NAN;
    }
    FisherSnedecor::new(d1, d2).map_or(f64::NAN, |d| d.sf(f.max(0.0)))
}

pub fn chi2_sf(x: f64, df: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    ChiSquared::new(df).map_or(f64::NAN, |d| d.sf(x.max(0.0)))
}

pub fn chi2_quantile(p: f64, df: f64) -> f64 {
    Gamma::new(df / 2.0, 1.0).map_or(f64::NAN, |g| 2.0 * g.inverse_cdf(p))
}

pub fn f_quantile(p: f64, d1: f64, d2: f64) -> f64 {
    crate::fit::Distribution::F { df1: d1, df2: d2 }.quantile(p)
}

/// Value exceeded with probability `alpha`.
pub fn f_critical(alpha: f64, d1: f64, d2: f64) -> f64 {
    crate::fit::Distribution::F { df1: d1, df2: d2 }.quantile(1.0 - alpha)
}

/// Asymptotic Kolmogorov distribution with Stephens' small-sample correction.
pub fn kolmogorov_sf(d: f64, n: usize) -> f64 {
    let rn = (n as f64).sqrt();
    let l = (rn + 0.12 + 0.11 / rn) * d;
    if l < 0.2 {
        return 1.0;
    }
    let mut sum = 0.0;
    for k in 1..=100 {
        let k = f64::from(k);
        let term = (-2.0 * k * k * l * l).exp();
        sum += if k as i32 % 2 == 1 { term } else { -term };
        if term < 1e-16 {
            break;
        }
    }
    (2.0 * sum).clamp(0.0, 1.0)
}

/// Holm step-down adjustment.
pub fn holm(p: &[f64]) -> Vec<f64> {
    let m = p.len();
    let mut order: Vec<usize> = (0..m).collect();
    order.sort_by(|a, b| p[*a].total_cmp(&p[*b]));
    let mut out = vec![0.0; m];
    let mut running: f64 = 0.0;
    for (rank, i) in order.into_iter().enumerate() {
        running = running.max(((m - rank) as f64 * p[i]).min(1.0));
        out[i] = running;
    }
    out
}

pub fn bonferroni(p: &[f64]) -> Vec<f64> {
    p.iter().map(|v| (v * p.len() as f64).min(1.0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_values() {
        assert!((norm_cdf(1.959963984540054) - 0.975).abs() < 1e-10);
        assert!((norm_quantile(0.975) - 1.959963984540054).abs() < 1e-9);
        assert!((t_two_sided(2.0, 10.0) - 0.07338803477074037).abs() < 1e-10);
        assert!((t_quantile(0.975, 10.0) - 2.2281388519649385).abs() < 1e-8);
        // Closed form for two numerator degrees of freedom.
        assert!((f_sf(4.0, 2.0, 27.0) - (1.0f64 + 8.0 / 27.0).powf(-13.5)).abs() < 1e-12);
        assert!((chi2_sf(5.991464547107979, 2.0) - 0.05).abs() < 1e-10);
        // Extreme tails must not collapse to zero.
        assert!(norm_two_sided(10.0) > 0.0 && t_two_sided(40.0, 100.0) > 0.0);
    }

    #[test]
    fn adjustments() {
        let p = [0.01, 0.04, 0.03];
        assert_eq!(bonferroni(&p), [0.03, 0.12, 0.09]);
        let h = holm(&p);
        assert!((h[0] - 0.03).abs() < 1e-15 && (h[1] - 0.06).abs() < 1e-15 && (h[2] - 0.06).abs() < 1e-15);
    }
}
