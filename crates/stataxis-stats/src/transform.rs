//! Power transformations.

use crate::descriptive::mean;
use crate::optimize::bisect;
use serde::Serialize;
use statrs::function::gamma::gamma_lr;
use stataxis_core::{t, Result, StatError};

/// `(x^λ − 1) / λ`, or the logarithm when λ is zero.
pub fn box_cox(x: f64, lambda: f64) -> f64 {
    if lambda.abs() < 1e-12 { x.ln() } else { (x.powf(lambda) - 1.0) / lambda }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct BoxCox {
    pub lambda: f64,
    /// Interval by likelihood ratio at 95 %.
    pub low: f64,
    pub high: f64,
    pub log_likelihood: f64,
}

/// Maximum of a function with a single peak, after a coarse search.
pub fn peak(f: impl Fn(f64) -> f64, lo: f64, hi: f64) -> f64 {
    const GRID: usize = 80;
    let at = |i: usize| lo + (hi - lo) * i as f64 / GRID as f64;
    let best = (0..=GRID).max_by(|a, b| f(at(*a)).total_cmp(&f(at(*b)))).unwrap_or(0);
    let (mut a, mut b) = (at(best.saturating_sub(1)), at((best + 1).min(GRID)));
    let g = (5f64.sqrt() - 1.0) / 2.0;
    for _ in 0..70 {
        let (c, d) = (b - g * (b - a), a + g * (b - a));
        if f(c) >= f(d) { b = d } else { a = c }
    }
    0.5 * (a + b)
}

/// Estimates λ by maximum likelihood. `spread` gives the mean square of the
/// residuals of the transformed values, so it also serves for a model.
pub fn estimate_with(values: &[f64], spread: impl Fn(&[f64]) -> f64) -> Result<BoxCox> {
    if values.len() < 3 {
        return Err(StatError::insufficient(t!("la transformación"), 3, values.len()));
    }
    if values.iter().any(|v| *v <= 0.0) {
        return Err(StatError::invalid(t!("La transformación de Box-Cox exige valores positivos.")));
    }
    if values.iter().all(|v| *v == values[0]) {
        return Err(StatError::invalid(t!("la columna es constante y no se puede escalar.")));
    }
    let n = values.len() as f64;
    let logs: f64 = values.iter().map(|v| v.ln()).sum();
    let ll = |l: f64| {
        let z: Vec<f64> = values.iter().map(|v| box_cox(*v, l)).collect();
        let v = (l - 1.0) * logs - n / 2.0 * spread(&z).ln();
        if v.is_finite() { v } else { f64::MIN }
    };
    const REACH: f64 = 5.0;
    let lambda = peak(ll, -REACH, REACH);
    let top = ll(lambda);
    // Half of the 95 % quantile of a chi-squared with one degree of freedom.
    let cut = top - bisect(|x| gamma_lr(0.5, x) - 0.95, 1.0, 3.0, 80);
    let edge = |out: f64| if ll(out) > cut { out } else { bisect(|l| ll(l) - cut, out, lambda, 80) };
    Ok(BoxCox { lambda, low: edge(-2.0 * REACH), high: edge(2.0 * REACH), log_likelihood: top })
}

pub fn estimate(values: &[f64]) -> Result<BoxCox> {
    estimate_with(values, |z| {
        let m = mean(z);
        z.iter().map(|v| (v - m).powi(2)).sum::<f64>() / z.len() as f64
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference values from `scipy.stats.boxcox` 1.x.
    #[test]
    fn box_cox_by_maximum_likelihood() {
        let x = [1.2, 3.4, 2.2, 8.9, 15.1, 4.4, 6.7, 2.9, 30.2, 5.5, 1.9, 7.3];
        let b = estimate(&x).unwrap();
        assert!((b.lambda + 0.18275566).abs() < 1e-6, "{b:?}");
        assert!((b.low + 0.8278159095548).abs() < 1e-6 && (b.high - 0.4201801783167).abs() < 1e-6, "{b:?}");
        assert!((b.log_likelihood + 17.47564784990937).abs() < 1e-9);
        assert!(estimate(&[1.0, 0.0, 2.0]).is_err() && estimate(&[2.0; 5]).is_err());
    }
}
