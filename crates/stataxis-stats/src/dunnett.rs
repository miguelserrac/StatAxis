//! Dunnett's distribution: the largest of several correlated t ratios that
//! share the control and the variance.

use crate::dist::{chi2_quantile, norm_cdf, norm_pdf, norm_quantile, t_quantile};
use crate::studentized::integrate;
use statrs::function::gamma::ln_gamma;

/// Correlations of the comparisons with the control.
#[derive(Debug, Clone)]
pub struct Dunnett {
    /// When every correlation is the product of two of these, the integral has
    /// two dimensions.
    factor: Option<Vec<f64>>,
    /// Lower triangle of the Cholesky factor, by rows.
    lower: Vec<Vec<f64>>,
    /// Ratio between the estimated and the true deviation in each point of the lattice.
    scales: Vec<f64>,
    df: f64,
}

/// Points of the lattice when there is no simple structure.
const POINTS: usize = 6_007;
/// Degrees of freedom from which the deviation is taken as known.
const LARGE: f64 = 20_000.0;
const PRIMES: [f64; 32] = [
    2.0, 3.0, 5.0, 7.0, 11.0, 13.0, 17.0, 19.0, 23.0, 29.0, 31.0, 37.0, 41.0, 43.0, 47.0, 53.0, 59.0, 61.0, 67.0, 71.0, 73.0, 79.0, 83.0, 89.0, 97.0, 101.0, 103.0, 107.0, 109.0, 113.0, 127.0, 131.0,
];

impl Dunnett {
    /// Groups of these sizes against a control, all with the same variance.
    pub fn groups(control: usize, sizes: &[usize], df: f64) -> Self {
        let l: Vec<f64> = sizes.iter().map(|n| (*n as f64 / (*n + control) as f64).sqrt()).collect();
        Self { factor: Some(l), lower: vec![], scales: vec![], df }
    }

    /// Any contrasts with these covariances.
    pub fn new(covariance: &[Vec<f64>], df: f64) -> Self {
        let k = covariance.len();
        let r = |i: usize, j: usize| covariance[i][j] / (covariance[i][i] * covariance[j][j]).sqrt();
        let factor = one_factor(k, &r);
        let scales = if factor.is_some() {
            vec![]
        } else {
            (0..POINTS).map(|n| if df > LARGE { 1.0 } else { (chi2_quantile(point(n, k - 1).clamp(1e-12, 1.0 - 1e-12), df) / df).sqrt() }).collect()
        };
        Self { factor, lower: cholesky(k, &r), scales, df }
    }

    /// `P(max |T| > q)`.
    pub fn sf(&self, q: f64) -> f64 {
        if q.is_nan() {
            return f64::NAN;
        }
        if q <= 0.0 {
            return 1.0;
        }
        let inside = |w: f64| match &self.factor {
            Some(l) => within(l, w),
            None => 0.0,
        };
        let p = if self.factor.is_none() {
            self.lattice(q)
        } else if self.df > LARGE {
            inside(q)
        } else {
            // Over the ratio between the estimated and the true deviation.
            let half = self.df / 2.0;
            let log_c = 2f64.ln() + half * half.ln() - ln_gamma(half);
            let spread = 8.0 / self.df.sqrt();
            integrate(|s| if s <= 0.0 { 0.0 } else { (log_c + (self.df - 1.0) * s.ln() - half * s * s).exp() * inside(q * s) }, (1.0 - spread).max(0.0), 1.0 + spread, 8)
        };
        (1.0 - p).clamp(0.0, 1.0)
    }

    /// Value that the largest ratio exceeds with probability `alpha`.
    pub fn critical(&self, alpha: f64) -> f64 {
        let k = self.factor.as_ref().map_or(self.lower.len(), Vec::len) as f64;
        // Between a single comparison and Bonferroni's bound.
        let (lo, hi) = (t_quantile(1.0 - alpha / 2.0, self.df), t_quantile(1.0 - alpha / (2.0 * k), self.df));
        if k < 2.0 {
            return lo;
        }
        // False position with Illinois' correction, on the logarithm.
        let f = |q: f64| (self.sf(q).max(1e-300) / alpha).ln();
        let (mut a, mut b) = (lo * 0.999, hi * 1.001);
        let (mut fa, mut fb) = (f(a), f(b));
        for _ in 0..30 {
            if fb == fa {
                break;
            }
            let c = (a * fb - b * fa) / (fb - fa);
            let fc = f(c);
            let done = (c - b).abs() < 1e-9 * c;
            if fc * fb < 0.0 {
                (a, fa) = (b, fb);
            } else {
                fa /= 2.0;
            }
            (b, fb) = (c, fc);
            if done || fc.abs() < 1e-10 {
                break;
            }
        }
        b
    }

    /// Genz's transformation on a fixed lattice.
    fn lattice(&self, q: f64) -> f64 {
        let k = self.lower.len();
        let mut total = 0.0;
        let mut y = vec![0.0; k];
        for n in 0..POINTS {
            let w = q * self.scales[n];
            let mut p = 1.0;
            for i in 0..k {
                let shift: f64 = (0..i).map(|j| self.lower[i][j] * y[j]).sum();
                let d = self.lower[i][i];
                if d < 1e-9 {
                    // It is a combination of the previous ones.
                    if shift.abs() > w {
                        p = 0.0;
                        break;
                    }
                    continue;
                }
                let (a, b) = (norm_cdf((-w - shift) / d), norm_cdf((w - shift) / d));
                p *= (b - a).max(0.0);
                if p == 0.0 {
                    break;
                }
                if i + 1 < k {
                    y[i] = norm_quantile((a + point(n, i) * (b - a)).clamp(1e-15, 1.0 - 1e-15));
                }
            }
            total += p;
        }
        total / POINTS as f64
    }
}

/// Coordinate `d` of a point of Richtmyer's lattice, folded to make the function periodic.
fn point(n: usize, d: usize) -> f64 {
    let v = ((n as f64 + 0.5) * PRIMES[d % PRIMES.len()].sqrt() + 0.5 * (d / PRIMES.len()) as f64).fract();
    (2.0 * v - 1.0).abs()
}

/// `P(|λᵢ·Z₀ + √(1−λᵢ²)·Zᵢ| ≤ w for all i)`.
fn within(l: &[f64], w: f64) -> f64 {
    integrate(
        |z| {
            norm_pdf(z)
                * l.iter()
                    .map(|l| {
                        let s = (1.0 - l * l).sqrt();
                        norm_cdf((w - l * z) / s) - norm_cdf((-w - l * z) / s)
                    })
                    .product::<f64>()
        },
        -8.0,
        8.0,
        10,
    )
}

fn one_factor(k: usize, r: &dyn Fn(usize, usize) -> f64) -> Option<Vec<f64>> {
    let l: Vec<f64> = match k {
        0 => return None,
        1 => vec![0.0],
        2 => vec![r(0, 1).abs().sqrt(), r(0, 1).abs().sqrt() * r(0, 1).signum()],
        _ => (0..k)
            .map(|i| {
                let (a, b) = if i == 0 { (1, 2) } else if i == 1 { (0, 2) } else { (0, 1) };
                (r(i, a) * r(i, b) / r(a, b)).sqrt()
            })
            .collect(),
    };
    let fits = l.iter().all(|v| v.is_finite() && v.abs() < 0.999_999) && (0..k).all(|i| (0..i).all(|j| (l[i] * l[j] - r(i, j)).abs() < 1e-9));
    fits.then_some(l)
}

fn cholesky(k: usize, r: &dyn Fn(usize, usize) -> f64) -> Vec<Vec<f64>> {
    let mut l = vec![vec![0.0; k]; k];
    for i in 0..k {
        for j in 0..=i {
            let s: f64 = r(i, j) - (0..j).map(|m| l[i][m] * l[j][m]).sum::<f64>();
            l[i][j] = if i == j { s.max(0.0).sqrt() } else if l[j][j] > 1e-9 { s / l[j][j] } else { 0.0 };
        }
    }
    l
}
