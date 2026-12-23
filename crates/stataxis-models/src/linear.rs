//! Ordinary and weighted least squares with full diagnostics.

use stataxis_core::t;
use crate::formula::Design;
use faer::Mat;
use stataxis_core::{Result, StatError};
use stataxis_stats::dist::{chi2_sf, f_sf, t_quantile, t_two_sided};
use stataxis_stats::linalg::{from_columns, inverse_spd, least_squares, solve_spd};

#[derive(Debug, Clone, serde::Serialize)]
pub struct Coefficient {
    pub name: String,
    pub estimate: f64,
    pub std_error: f64,
    pub t: f64,
    pub p_value: f64,
    pub ci_low: f64,
    pub ci_high: f64,
    pub vif: Option<f64>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct LinearFit {
    pub coefficients: Vec<Coefficient>,
    pub n: usize,
    pub df_residual: f64,
    pub r_squared: f64,
    pub adj_r_squared: f64,
    pub sigma: f64,
    pub f_statistic: f64,
    pub f_p_value: f64,
    pub log_likelihood: f64,
    pub aic: f64,
    pub bic: f64,
    pub durbin_watson: f64,
    pub breusch_pagan: f64,
    pub breusch_pagan_p: f64,
    pub fitted: Vec<f64>,
    pub residuals: Vec<f64>,
    /// Internally studentised residuals.
    pub studentized: Vec<f64>,
    pub leverage: Vec<f64>,
    pub cooks_distance: Vec<f64>,
    pub mean_ci: (Vec<f64>, Vec<f64>),
    pub prediction_ci: (Vec<f64>, Vec<f64>),
    /// Covariance of the coefficients.
    #[serde(skip)]
    pub covariance: Mat<f64>,
}

impl LinearFit {
    /// Mean at a row of the model matrix and its standard error.
    pub fn at(&self, x: &[f64]) -> (f64, f64) {
        let mean = x.iter().zip(&self.coefficients).map(|(x, c)| x * c.estimate).sum();
        let v: f64 = x.iter().enumerate().map(|(i, a)| a * x.iter().enumerate().map(|(j, b)| self.covariance[(i, j)] * b).sum::<f64>()).sum();
        (mean, v.max(0.0).sqrt())
    }
}

/// Global F statistic for a robust covariance (Wald form).
fn wald_f(beta: &[f64], covariance: &Mat<f64>, first: usize, context: &str) -> Result<f64> {
    let k = beta.len() - first;
    let v = Mat::from_fn(k, k, |i, j| covariance[(i + first, j + first)]);
    let b = Mat::from_fn(k, 1, |i, _| beta[i + first]);
    let x = solve_spd(v.as_ref(), b.as_ref(), context)?;
    Ok((0..k).map(|i| b[(i, 0)] * x[(i, 0)]).sum::<f64>() / k as f64)
}

/// Fits the model. `weights` turns it into WLS and `hc3` switches the
/// inference (coefficients, F and fitted mean) to a heteroscedasticity-consistent
/// covariance.
pub fn fit(d: &Design, weights: Option<&[f64]>, hc3: bool, alpha: f64) -> Result<LinearFit> {
    const CONTEXT: &str = t!("la regresión lineal");
    let (n, p) = (d.n(), d.p());
    if n <= p {
        return Err(StatError::insufficient(CONTEXT, p + 1, n));
    }
    let w: Vec<f64> = match weights {
        Some(w) => {
            if w.len() != n || w.iter().any(|v| !(v.is_finite() && *v > 0.0)) {
                return Err(StatError::invalid(t!("Los pesos deben ser positivos en todas las filas usadas por el modelo.")));
            }
            w.to_vec()
        }
        None => vec![1.0; n],
    };
    let xw = Mat::from_fn(n, p, |i, j| d.x[(i, j)] * w[i].sqrt());
    let yw: Vec<f64> = d.y.iter().zip(&w).map(|(y, w)| y * w.sqrt()).collect();
    let (beta, xtx_inv) = least_squares(xw.as_ref(), &yw, CONTEXT)?;

    let row = |i: usize| (0..p).map(move |j| d.x[(i, j)]);
    let fitted: Vec<f64> = (0..n).map(|i| row(i).zip(&beta).map(|(x, b)| x * b).sum()).collect();
    let residuals: Vec<f64> = d.y.iter().zip(&fitted).map(|(y, f)| y - f).collect();
    let ssr: f64 = residuals.iter().zip(&w).map(|(e, w)| w * e * e).sum();
    let df = (n - p) as f64;
    let s2 = ssr / df;
    let sw: f64 = w.iter().sum();
    let my = d.y.iter().zip(&w).map(|(y, w)| y * w).sum::<f64>() / sw;
    let sst: f64 = if d.intercept {
        d.y.iter().zip(&w).map(|(y, w)| w * (y - my).powi(2)).sum()
    } else {
        d.y.iter().zip(&w).map(|(y, w)| w * y * y).sum()
    };
    if sst <= 0.0 {
        return Err(StatError::invalid(t!("La variable respuesta es constante.")));
    }
    // h_ii / w_i, the variance factor of the fitted mean.
    let quad: Vec<f64> = (0..n)
        .map(|i| {
            let mut s = 0.0;
            for a in 0..p {
                let inner: f64 = (0..p).map(|b| xtx_inv[(a, b)] * d.x[(i, b)]).sum();
                s += d.x[(i, a)] * inner;
            }
            s
        })
        .collect();
    let leverage: Vec<f64> = quad.iter().zip(&w).map(|(q, w)| (q * w).min(1.0)).collect();
    let studentized: Vec<f64> = (0..n)
        .map(|i| residuals[i] * w[i].sqrt() / (s2 * (1.0 - leverage[i]).max(1e-12)).sqrt())
        .collect();
    let cooks = (0..n)
        .map(|i| studentized[i].powi(2) * leverage[i] / ((1.0 - leverage[i]).max(1e-12) * p as f64))
        .collect();

    let covariance = if hc3 {
        let mut meat = Mat::<f64>::zeros(p, p);
        for i in 0..n {
            let u = w[i] * residuals[i] / (1.0 - leverage[i]).max(1e-12);
            for a in 0..p {
                for b in 0..p {
                    meat[(a, b)] += u * u * d.x[(i, a)] * d.x[(i, b)];
                }
            }
        }
        &xtx_inv * &meat * &xtx_inv
    } else {
        Mat::from_fn(p, p, |i, j| xtx_inv[(i, j)] * s2)
    };
    let tq = t_quantile(1.0 - alpha / 2.0, df);
    let vif = variance_inflation(d);
    let coefficients = (0..p)
        .map(|j| {
            let se = covariance[(j, j)].max(0.0).sqrt();
            let t = beta[j] / se;
            Coefficient {
                name: d.names[j].clone(),
                estimate: beta[j],
                std_error: se,
                t,
                p_value: t_two_sided(t, df),
                ci_low: beta[j] - tq * se,
                ci_high: beta[j] + tq * se,
                vif: vif[j],
            }
        })
        .collect();

    let nf = n as f64;
    let k = (p - usize::from(d.intercept)) as f64;
    let r2 = 1.0 - ssr / sst;
    let f = if k == 0.0 {
        f64::NAN
    } else if hc3 {
        wald_f(&beta, &covariance, usize::from(d.intercept), CONTEXT)?
    } else {
        (sst - ssr) / k / s2
    };
    let ll = -nf / 2.0 * ((2.0 * std::f64::consts::PI * ssr / nf).ln() + 1.0) + 0.5 * w.iter().map(|w| w.ln()).sum::<f64>();
    // Variance of the fitted mean with the covariance of the coefficients.
    let mean_variance: Vec<f64> = (0..n)
        .map(|i| (0..p).map(|a| d.x[(i, a)] * (0..p).map(|b| covariance[(a, b)] * d.x[(i, b)]).sum::<f64>()).sum::<f64>().max(0.0))
        .collect();
    let band = |variance: &dyn Fn(usize) -> f64| {
        let half: Vec<f64> = (0..n).map(|i| tq * variance(i).sqrt()).collect();
        (
            fitted.iter().zip(&half).map(|(f, h)| f - h).collect::<Vec<_>>(),
            fitted.iter().zip(&half).map(|(f, h)| f + h).collect::<Vec<_>>(),
        )
    };
    let mean_ci = band(&|i| mean_variance[i]);
    let prediction_ci = band(&|i| mean_variance[i] + s2 / w[i]);
    let e: Vec<f64> = residuals.iter().zip(&w).map(|(e, w)| e * w.sqrt()).collect();
    let dw = e.windows(2).map(|v| (v[1] - v[0]).powi(2)).sum::<f64>() / ssr;
    let (bp, bp_p) = breusch_pagan(d, &e);
    Ok(LinearFit {
        coefficients,
        n,
        df_residual: df,
        r_squared: r2,
        adj_r_squared: 1.0 - (1.0 - r2) * (nf - f64::from(u8::from(d.intercept))) / df,
        sigma: s2.sqrt(),
        f_statistic: f,
        f_p_value: if k > 0.0 { f_sf(f, k, df) } else { f64::NAN },
        log_likelihood: ll,
        aic: -2.0 * ll + 2.0 * p as f64,
        bic: -2.0 * ll + p as f64 * nf.ln(),
        durbin_watson: dw,
        breusch_pagan: bp,
        breusch_pagan_p: bp_p,
        fitted,
        residuals,
        studentized,
        leverage,
        cooks_distance: cooks,
        mean_ci,
        prediction_ci,
        covariance,
    })
}

/// Koenker's studentised Breusch-Pagan test: `n R²` of the squared residuals.
fn breusch_pagan(d: &Design, e: &[f64]) -> (f64, f64) {
    let k = d.p() - usize::from(d.intercept);
    if k == 0 {
        return (f64::NAN, f64::NAN);
    }
    let sq: Vec<f64> = e.iter().map(|v| v * v).collect();
    let Ok((b, _)) = least_squares(d.x.as_ref(), &sq, "Breusch-Pagan") else {
        return (f64::NAN, f64::NAN);
    };
    let m = sq.iter().sum::<f64>() / sq.len() as f64;
    let (mut rss, mut tss) = (0.0, 0.0);
    for (i, v) in sq.iter().enumerate() {
        let f: f64 = b.iter().enumerate().map(|(j, b)| b * d.x[(i, j)]).sum();
        rss += (v - f).powi(2);
        tss += (v - m).powi(2);
    }
    let lm = sq.len() as f64 * (1.0 - rss / tss);
    (lm, chi2_sf(lm, k as f64))
}

/// Diagonal of the inverse correlation matrix of the predictors.
fn variance_inflation(d: &Design) -> Vec<Option<f64>> {
    let first = usize::from(d.intercept);
    let k = d.p() - first;
    let mut out = vec![None; d.p()];
    if k < 2 || !d.intercept {
        return out;
    }
    let cols: Vec<Vec<f64>> = (first..d.p())
        .map(|j| {
            let c: Vec<f64> = (0..d.n()).map(|i| d.x[(i, j)]).collect();
            let m = c.iter().sum::<f64>() / c.len() as f64;
            let s = c.iter().map(|v| (v - m).powi(2)).sum::<f64>().sqrt();
            c.iter().map(|v| (v - m) / s).collect()
        })
        .collect();
    let z = from_columns(&cols);
    let r = z.transpose() * &z;
    if let Ok(inv) = inverse_spd(r.as_ref(), "VIF") {
        for j in 0..k {
            out[j + first] = Some(inv[(j, j)]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formula::Formula;
    use stataxis_core::{Column, Table};

    #[test]
    fn simple_regression_by_hand() {
        // x = 1..5, y = 2, 4, 5, 4, 5: slope 0.6, intercept 2.2, R² = 0.6.
        let t = Table::new(vec![
            Column::numeric("x", vec![1.0, 2.0, 3.0, 4.0, 5.0]),
            Column::numeric("y", vec![2.0, 4.0, 5.0, 4.0, 5.0]),
        ]);
        let d = Formula::parse("y ~ x").unwrap().design(&t).unwrap();
        let f = fit(&d, None, false, 0.05).unwrap();
        assert!((f.coefficients[0].estimate - 2.2).abs() < 1e-12 && (f.coefficients[1].estimate - 0.6).abs() < 1e-12);
        assert!((f.r_squared - 0.6).abs() < 1e-12);
        assert!((f.sigma - 0.8f64.sqrt()).abs() < 1e-12);
        assert!((f.leverage.iter().sum::<f64>() - 2.0).abs() < 1e-12);
        // The slope t statistic squared equals the global F.
        assert!((f.coefficients[1].t.powi(2) - f.f_statistic).abs() < 1e-10);
        // Constant weights leave the estimates unchanged.
        let w = fit(&d, Some(&[2.0; 5]), false, 0.05).unwrap();
        assert!((w.coefficients[1].std_error - f.coefficients[1].std_error).abs() < 1e-12);
        assert!(fit(&d, Some(&[0.0; 5]), false, 0.05).is_err());
    }
}
