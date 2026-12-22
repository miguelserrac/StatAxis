//! Ridge, Lasso and Elastic Net by coordinate descent on standardised data.

use stataxis_core::{t, tf};
use rayon::prelude::*;
use stataxis_core::rng::{seeded_rng, shuffle};
use stataxis_core::{Result, RunContext, StatError};

#[derive(Debug, Clone, serde::Serialize)]
pub struct PathPoint {
    pub lambda: f64,
    /// Coefficients on the original scale.
    pub coefficients: Vec<f64>,
    pub intercept: f64,
    pub cv_mean: f64,
    pub cv_se: f64,
    pub nonzero: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RegularizedFit {
    pub path: Vec<PathPoint>,
    /// Index of the minimum cross-validation error.
    pub best: usize,
    /// Largest penalty within one standard error of the minimum.
    pub one_se: usize,
}

struct Standardized {
    x: Vec<Vec<f64>>,
    y: Vec<f64>,
    mean: Vec<f64>,
    scale: Vec<f64>,
    y_mean: f64,
}

fn standardize(x: &[Vec<f64>], y: &[f64], rows: &[usize]) -> Standardized {
    let n = rows.len() as f64;
    let y_mean = rows.iter().map(|i| y[*i]).sum::<f64>() / n;
    let (mut xs, mut mean, mut scale) = (vec![], vec![], vec![]);
    for c in x {
        let m = rows.iter().map(|i| c[*i]).sum::<f64>() / n;
        let s = (rows.iter().map(|i| (c[*i] - m).powi(2)).sum::<f64>() / n).sqrt();
        let s = if s > 0.0 { s } else { 1.0 };
        xs.push(rows.iter().map(|i| (c[*i] - m) / s).collect());
        mean.push(m);
        scale.push(s);
    }
    Standardized {
        x: xs,
        y: rows.iter().map(|i| y[*i] - y_mean).collect(),
        mean,
        scale,
        y_mean,
    }
}

/// Minimises `1/(2n) ||y - Xb||² + λ (α |b|₁ + (1 - α)/2 ||b||²)` along a
/// decreasing sequence of penalties with warm starts.
fn descend(s: &Standardized, lambdas: &[f64], l1_ratio: f64, ctx: &RunContext) -> Result<Vec<Vec<f64>>> {
    let n = s.y.len() as f64;
    let p = s.x.len();
    let mut b = vec![0.0; p];
    let mut r = s.y.clone();
    let y_scale = (s.y.iter().map(|v| v * v).sum::<f64>() / n).sqrt().max(1e-300);
    let mut out = Vec::with_capacity(lambdas.len());
    for l in lambdas {
        for _ in 0..20_000 {
            let mut change: f64 = 0.0;
            for j in 0..p {
                let rho = s.x[j].iter().zip(&r).map(|(x, r)| x * r).sum::<f64>() / n + b[j];
                let t = l * l1_ratio;
                let soft = rho.signum() * (rho.abs() - t).max(0.0);
                let new = soft / (1.0 + l * (1.0 - l1_ratio));
                let d = new - b[j];
                if d != 0.0 {
                    for (r, x) in r.iter_mut().zip(&s.x[j]) {
                        *r -= d * x;
                    }
                    b[j] = new;
                    change = change.max(d.abs());
                }
            }
            if change < 1e-9 * y_scale {
                break;
            }
        }
        ctx.check()?;
        out.push(b.clone());
    }
    Ok(out)
}

fn unscale(s: &Standardized, b: &[f64]) -> (Vec<f64>, f64) {
    let coef: Vec<f64> = b.iter().zip(&s.scale).map(|(b, s)| b / s).collect();
    let intercept = s.y_mean - coef.iter().zip(&s.mean).map(|(b, m)| b * m).sum::<f64>();
    (coef, intercept)
}

/// `x` holds the predictors by column, without the intercept.
pub fn fit(x: &[Vec<f64>], y: &[f64], l1_ratio: f64, folds: usize, n_lambdas: usize, ctx: &RunContext) -> Result<RegularizedFit> {
    let n = y.len();
    if x.is_empty() {
        return Err(StatError::invalid(t!("La regularización necesita al menos un predictor.")));
    }
    if !(2..=20).contains(&folds) || n < folds * 3 {
        return Err(StatError::insufficient(tf!("la validación cruzada con {} particiones", folds), folds.max(2) * 3, n));
    }
    if !(0.0..=1.0).contains(&l1_ratio) {
        return Err(StatError::invalid(t!("La proporción L1 debe estar entre 0 y 1.")));
    }
    let all: Vec<usize> = (0..n).collect();
    let full = standardize(x, y, &all);
    let max_corr = full
        .x
        .iter()
        .map(|c| (c.iter().zip(&full.y).map(|(a, b)| a * b).sum::<f64>() / n as f64).abs())
        .fold(0.0, f64::max);
    if max_corr <= 0.0 {
        return Err(StatError::invalid(t!("La respuesta es constante o no guarda relación con ningún predictor.")));
    }
    // Ridge never reaches exactly zero, so its path starts from a larger penalty.
    let top = max_corr / l1_ratio.max(1e-3);
    let ratio: f64 = if l1_ratio < 0.01 { 1e-7 } else { 1e-4 };
    let m = n_lambdas.clamp(10, 200);
    let lambdas: Vec<f64> = (0..m).map(|i| top * ratio.powf(i as f64 / (m - 1) as f64)).collect();

    let mut order = all.clone();
    shuffle(&mut order, &mut seeded_rng(ctx.seed, 21));
    let errors: Vec<Vec<f64>> = (0..folds)
        .into_par_iter()
        .map(|k| {
            let train: Vec<usize> = order.iter().enumerate().filter(|(i, _)| i % folds != k).map(|(_, r)| *r).collect();
            let test: Vec<usize> = order.iter().enumerate().filter(|(i, _)| i % folds == k).map(|(_, r)| *r).collect();
            let s = standardize(x, y, &train);
            let path = descend(&s, &lambdas, l1_ratio, ctx)?;
            Ok(path
                .iter()
                .map(|b| {
                    let (c, a) = unscale(&s, b);
                    test.iter()
                        .map(|i| {
                            let f = a + c.iter().zip(x).map(|(b, x)| b * x[*i]).sum::<f64>();
                            (y[*i] - f).powi(2)
                        })
                        .sum::<f64>()
                        / test.len() as f64
                })
                .collect())
        })
        .collect::<Result<_>>()?;
    let path: Vec<PathPoint> = descend(&full, &lambdas, l1_ratio, ctx)?
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let e: Vec<f64> = errors.iter().map(|f| f[i]).collect();
            let (coefficients, intercept) = unscale(&full, b);
            PathPoint {
                lambda: lambdas[i],
                nonzero: b.iter().filter(|v| **v != 0.0).count(),
                coefficients,
                intercept,
                cv_mean: stataxis_stats::descriptive::mean(&e),
                cv_se: stataxis_stats::descriptive::std_dev(&e) / (folds as f64).sqrt(),
            }
        })
        .collect();
    let best = (0..m).min_by(|a, b| path[*a].cv_mean.total_cmp(&path[*b].cv_mean)).unwrap_or(0);
    let limit = path[best].cv_mean + path[best].cv_se;
    let one_se = (0..=best).find(|i| path[*i].cv_mean <= limit).unwrap_or(best);
    Ok(RegularizedFit { path, best, one_se })
}

#[cfg(test)]
mod tests {
    use super::*;
    use stataxis_core::rng::open_uniform;
    use stataxis_stats::dist::norm_quantile;

    fn data() -> (Vec<Vec<f64>>, Vec<f64>) {
        let mut r = seeded_rng(3, 0);
        let x: Vec<Vec<f64>> = (0..6).map(|_| (0..150).map(|_| norm_quantile(open_uniform(&mut r))).collect()).collect();
        let y = (0..150)
            .map(|i| 4.0 + 3.0 * x[0][i] - 2.0 * x[1][i] + 0.5 * norm_quantile(open_uniform(&mut r)))
            .collect();
        (x, y)
    }

    #[test]
    fn lasso_selects_the_true_variables() {
        let (x, y) = data();
        let f = fit(&x, &y, 1.0, 5, 60, &RunContext::default()).unwrap();
        assert_eq!(f.path[0].nonzero, 0);
        let p = &f.path[f.one_se];
        assert!((p.coefficients[0] - 3.0).abs() < 0.3 && (p.coefficients[1] + 2.0).abs() < 0.3);
        assert!(p.coefficients[2..].iter().all(|c| c.abs() < 0.05));
        assert!(f.one_se <= f.best);
    }

    #[test]
    fn ridge_matches_the_closed_form() {
        let (x, y) = data();
        let f = fit(&x, &y, 0.0, 5, 20, &RunContext::default()).unwrap();
        let point = &f.path[12];
        let all: Vec<usize> = (0..150).collect();
        let s = standardize(&x, &y, &all);
        // (Z'Z/n + λI) b = Z'y/n
        let a = faer::Mat::from_fn(6, 6, |i, j| {
            s.x[i].iter().zip(&s.x[j]).map(|(a, b)| a * b).sum::<f64>() / 150.0 + if i == j { point.lambda } else { 0.0 }
        });
        let rhs: Vec<f64> = s.x.iter().map(|c| c.iter().zip(&s.y).map(|(a, b)| a * b).sum::<f64>() / 150.0).collect();
        let b = stataxis_stats::linalg::solve_spd(a.as_ref(), stataxis_stats::linalg::column(&rhs).as_ref(), "t").unwrap();
        for j in 0..6 {
            assert!((b[(j, 0)] / s.scale[j] - point.coefficients[j]).abs() < 1e-6);
        }
    }

    #[test]
    fn rejects_bad_input_and_cancellation() {
        let (x, y) = data();
        assert!(fit(&x, &y[..], 2.0, 5, 20, &RunContext::default()).is_err());
        assert!(fit(&[], &y, 1.0, 5, 20, &RunContext::default()).is_err());
        let ctx = RunContext::default();
        ctx.cancel.cancel();
        assert!(matches!(fit(&x, &y, 1.0, 5, 20, &ctx), Err(StatError::Cancelled)));
    }
}
