//! GARCH(1,1) by Gaussian quasi-maximum likelihood.

use stataxis_core::t;
use faer::Mat;
use stataxis_core::{Result, StatError};
use stataxis_stats::descriptive::{mean, variance};
use stataxis_stats::dist::norm_two_sided;
use stataxis_stats::linalg::{from_rows, inverse_spd};
use stataxis_stats::optimize::nelder_mead;

#[derive(Debug, Clone, serde::Serialize)]
pub struct GarchParameter {
    pub name: &'static str,
    pub estimate: f64,
    pub std_error: f64,
    pub p_value: f64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Garch {
    /// μ, ω, α and β with Bollerslev-Wooldridge robust standard errors.
    pub parameters: Vec<GarchParameter>,
    pub persistence: f64,
    pub unconditional_variance: f64,
    pub half_life: f64,
    pub log_likelihood: f64,
    pub aic: f64,
    pub bic: f64,
    pub conditional_variance: Vec<f64>,
    pub standardized: Vec<f64>,
    next_variance: f64,
}

/// `[μ, ω, α, β]` on the working scale, with `initial` as pre-sample variance.
fn recursion(r: &[f64], p: &[f64], initial: f64) -> (Vec<f64>, Vec<f64>, f64) {
    let mut h = p[1] + (p[2] + p[3]) * initial;
    let mut var = Vec::with_capacity(r.len());
    let mut ll = Vec::with_capacity(r.len());
    for x in r {
        let e2 = (x - p[0]).powi(2);
        var.push(h);
        ll.push(-0.5 * ((2.0 * std::f64::consts::PI).ln() + h.ln() + e2 / h));
        h = p[1] + p[2] * e2 + p[3] * h;
    }
    (var, ll, h)
}

/// Unconstrained values to parameters with ω > 0, α, β ≥ 0 and α + β < 1.
fn constrained(u: &[f64], v0: f64) -> [f64; 4] {
    let logistic = |x: f64| 1.0 / (1.0 + (-x).exp());
    let persistence = 0.9999 * logistic(u[2]);
    let alpha = persistence * logistic(u[3]);
    // ω is expressed through the unconditional variance.
    let omega = v0 * u[1].exp() * (1.0 - persistence);
    [u[0], omega, alpha, persistence - alpha]
}

pub fn fit(returns: &[f64]) -> Result<Garch> {
    let n = returns.len();
    if n < 100 {
        return Err(StatError::insufficient("GARCH(1,1)", 100, n));
    }
    let v = variance(returns);
    if v <= 0.0 || v.is_nan() {
        return Err(StatError::invalid(t!("La serie es constante: no tiene volatilidad que modelizar.")));
    }
    // Unit variance keeps the optimisation well scaled whatever the units.
    let scale = v.sqrt();
    let r: Vec<f64> = returns.iter().map(|x| x / scale).collect();
    let m = mean(&r);
    let initial = r.iter().map(|x| (x - m).powi(2)).sum::<f64>() / n as f64;
    let objective = |u: &[f64]| -recursion(&r, &constrained(u, initial), initial).1.iter().sum::<f64>() / n as f64;
    let mut best: Option<stataxis_stats::optimize::Minimum> = None;
    for start in [[m, 0.0, 3.0, -2.2], [m, 0.0, 1.0, -0.5]] {
        let s = nelder_mead(objective, &start, &[0.05, 0.3, 0.5, 0.5], 4_000, 1e-12);
        if best.as_ref().is_none_or(|b| s.value < b.value) {
            best = Some(s);
        }
    }
    let u = best
        .filter(|b| b.value.is_finite())
        .ok_or_else(|| StatError::NotConverged("GARCH(1,1)".into()))?
        .x;
    let p = constrained(&u, initial);
    let (var, ll, next) = recursion(&r, &p, initial);
    let se = robust_errors(&r, &p, initial);
    let log_likelihood = ll.iter().sum::<f64>() - n as f64 * scale.ln();
    let units = [scale, scale * scale, 1.0, 1.0];
    let names = ["μ", "ω", "α", "β"];
    let persistence = p[2] + p[3];
    Ok(Garch {
        parameters: (0..4)
            .map(|i| GarchParameter {
                name: names[i],
                estimate: p[i] * units[i],
                std_error: se[i] * units[i],
                p_value: norm_two_sided(p[i] / se[i]),
            })
            .collect(),
        persistence,
        unconditional_variance: p[1] / (1.0 - persistence) * scale * scale,
        half_life: if persistence > 0.0 { 0.5f64.ln() / persistence.ln() } else { 0.0 },
        log_likelihood,
        aic: -2.0 * log_likelihood + 8.0,
        bic: -2.0 * log_likelihood + 4.0 * (n as f64).ln(),
        standardized: r.iter().zip(&var).map(|(x, h)| (x - p[0]) / h.sqrt()).collect(),
        conditional_variance: var.iter().map(|h| h * scale * scale).collect(),
        next_variance: next * scale * scale,
    })
}

impl Garch {
    /// Variance forecasts, which decay geometrically to the unconditional level.
    pub fn forecast(&self, horizon: usize) -> Vec<f64> {
        (0..horizon)
            .map(|h| self.unconditional_variance + self.persistence.powi(h as i32) * (self.next_variance - self.unconditional_variance))
            .collect()
    }
}

/// Sandwich covariance `H⁻¹ (Σ s s') H⁻¹` from numerical derivatives.
fn robust_errors(r: &[f64], p: &[f64; 4], initial: f64) -> [f64; 4] {
    let h: Vec<f64> = p.iter().map(|x| 1e-4 * x.abs().max(1e-3)).collect();
    let ll = |d: &[(usize, f64)]| {
        let mut x = *p;
        for (i, s) in d {
            x[*i] += s * h[*i];
        }
        recursion(r, &x, initial).1
    };
    let sum = |v: Vec<f64>| v.iter().sum::<f64>();
    let f0 = sum(ll(&[]));
    let mut hess = vec![vec![0.0; 4]; 4];
    let mut scores = Vec::new();
    for i in 0..4 {
        let (a, b) = (ll(&[(i, 1.0)]), ll(&[(i, -1.0)]));
        scores.push(a.iter().zip(&b).map(|(x, y)| (x - y) / (2.0 * h[i])).collect::<Vec<_>>());
        hess[i][i] = -(sum(a) - 2.0 * f0 + sum(b)) / (h[i] * h[i]);
        for j in 0..i {
            let c = sum(ll(&[(i, 1.0), (j, 1.0)])) - sum(ll(&[(i, 1.0), (j, -1.0)])) - sum(ll(&[(i, -1.0), (j, 1.0)]))
                + sum(ll(&[(i, -1.0), (j, -1.0)]));
            hess[i][j] = -c / (4.0 * h[i] * h[j]);
            hess[j][i] = hess[i][j];
        }
    }
    let Ok(inv) = inverse_spd(from_rows(&hess).as_ref(), t!("la matriz de información")) else {
        return [f64::NAN; 4];
    };
    let meat = Mat::from_fn(4, 4, |i, j| scores[i].iter().zip(&scores[j]).map(|(a, b)| a * b).sum::<f64>());
    let cov = &inv * &meat * &inv;
    [0, 1, 2, 3].map(|i| cov[(i, i)].max(0.0).sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;
    use stataxis_core::rng::{open_uniform, seeded_rng};
    use stataxis_stats::dist::norm_quantile;

    #[test]
    fn recovers_parameters_in_small_units() {
        let (omega, alpha, beta) = (2e-6, 0.09, 0.88);
        let mut rng = seeded_rng(9, 0);
        let mut h: f64 = omega / (1.0 - alpha - beta);
        let r: Vec<f64> = (0..8_000)
            .map(|_| {
                let x = h.sqrt() * norm_quantile(open_uniform(&mut rng));
                h = omega + alpha * x * x + beta * h;
                x + 0.0004
            })
            .collect();
        let g = fit(&r).unwrap();
        let v = |i: usize| g.parameters[i].estimate;
        assert!((v(2) - alpha).abs() < 0.02 && (v(3) - beta).abs() < 0.03, "{:?}", g.parameters);
        assert!((v(1) / omega - 1.0).abs() < 0.5 && g.persistence < 1.0);
        assert!(g.parameters.iter().all(|p| p.std_error > 0.0));
        let f = g.forecast(2_000);
        assert!((f[1_999] / g.unconditional_variance - 1.0).abs() < 1e-3);
        assert!(fit(&r[..50]).is_err() && fit(&[0.0; 200]).is_err());
    }
}
