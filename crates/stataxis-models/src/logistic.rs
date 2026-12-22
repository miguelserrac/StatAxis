//! Binary logistic regression by iteratively reweighted least squares.

use stataxis_core::t;
use crate::formula::Design;
use faer::Mat;
use stataxis_core::{Result, StatError};
use stataxis_stats::dist::{chi2_sf, norm_quantile, norm_two_sided};
use stataxis_stats::linalg::{column, inverse_spd, solve_spd};

#[derive(Debug, Clone, serde::Serialize)]
pub struct OddsCoefficient {
    pub name: String,
    pub estimate: f64,
    pub std_error: f64,
    pub z: f64,
    pub p_value: f64,
    pub odds_ratio: f64,
    pub or_low: f64,
    pub or_high: f64,
}

#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct Threshold {
    pub threshold: f64,
    pub tp: f64,
    pub fp: f64,
    pub tn: f64,
    pub fn_: f64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct LogisticFit {
    pub coefficients: Vec<OddsCoefficient>,
    pub n: usize,
    pub positives: usize,
    pub log_likelihood: f64,
    pub null_log_likelihood: f64,
    pub mcfadden: f64,
    pub lr_statistic: f64,
    pub lr_p_value: f64,
    pub aic: f64,
    pub bic: f64,
    pub iterations: usize,
    pub separation: bool,
    pub probabilities: Vec<f64>,
    pub auc: f64,
    /// False and true positive rates.
    pub roc: (Vec<f64>, Vec<f64>),
    pub thresholds: Vec<Threshold>,
}

fn ln1pexp(v: f64) -> f64 {
    if v > 35.0 {
        v
    } else {
        v.exp().ln_1p()
    }
}

/// `l2` penalises every coefficient but the intercept.
pub fn fit(d: &Design, l2: f64, alpha: f64) -> Result<LogisticFit> {
    const CONTEXT: &str = t!("la regresión logística");
    let (n, p) = (d.n(), d.p());
    if d.y.iter().any(|v| *v != 0.0 && *v != 1.0) {
        return Err(StatError::invalid(t!("La respuesta debe ser binaria (0 y 1). Crea una columna derivada, por ejemplo if(x > 10, 1, 0).")));
    }
    let positives = d.y.iter().filter(|v| **v == 1.0).count();
    if positives == 0 || positives == n {
        return Err(StatError::invalid(t!("La respuesta tiene una sola clase; se necesitan ceros y unos.")));
    }
    if !(l2 >= 0.0 && l2.is_finite()) {
        return Err(StatError::invalid(t!("La penalización L2 no puede ser negativa.")));
    }
    let penalty = |j: usize| if d.intercept && j == 0 { 0.0 } else { l2 };
    let eta_of = |b: &[f64]| -> Vec<f64> { (0..n).map(|i| (0..p).map(|j| d.x[(i, j)] * b[j]).sum()).collect() };
    let ll_of = |eta: &[f64]| -> f64 { eta.iter().zip(&d.y).map(|(e, y)| y * e - ln1pexp(*e)).sum() };
    let objective = |b: &[f64], eta: &[f64]| ll_of(eta) - 0.5 * (0..p).map(|j| penalty(j) * b[j] * b[j]).sum::<f64>();

    let mut beta = vec![0.0; p];
    let mut eta = eta_of(&beta);
    let mut value = objective(&beta, &eta);
    let mut info = Mat::<f64>::zeros(p, p);
    let mut converged = false;
    let mut iterations = 0;
    for it in 1..=100 {
        iterations = it;
        let mu: Vec<f64> = eta.iter().map(|e| 1.0 / (1.0 + (-e).exp())).collect();
        let grad: Vec<f64> = (0..p)
            .map(|j| (0..n).map(|i| d.x[(i, j)] * (d.y[i] - mu[i])).sum::<f64>() - penalty(j) * beta[j])
            .collect();
        info = Mat::from_fn(p, p, |a, b| {
            if b > a {
                return 0.0;
            }
            (0..n).map(|i| mu[i] * (1.0 - mu[i]) * d.x[(i, a)] * d.x[(i, b)]).sum::<f64>() + if a == b { penalty(a) } else { 0.0 }
        });
        for a in 0..p {
            for b in a + 1..p {
                info[(a, b)] = info[(b, a)];
            }
        }
        let step = match solve_spd(info.as_ref(), column(&grad).as_ref(), CONTEXT) {
            Ok(s) => s,
            // Perfect separation drives the weights to zero.
            Err(_) if it > 5 => break,
            Err(e) => return Err(e),
        };
        let mut t = 1.0;
        let mut improved = false;
        for _ in 0..30 {
            let trial: Vec<f64> = (0..p).map(|j| beta[j] + t * step[(j, 0)]).collect();
            let e = eta_of(&trial);
            let v = objective(&trial, &e);
            if v >= value - 1e-12 * value.abs() {
                converged = (v - value).abs() < 1e-11 * (1.0 + value.abs());
                (beta, eta, value) = (trial, e, v);
                improved = true;
                break;
            }
            t /= 2.0;
        }
        if converged || !improved {
            converged |= !improved;
            break;
        }
        if eta.iter().map(|e| e.abs()).fold(0.0, f64::max) > 40.0 {
            break;
        }
    }
    let ll = ll_of(&eta);
    let separation = ll.abs() < 1e-3 * n as f64 || eta.iter().map(|e| e.abs()).fold(0.0, f64::max) > 30.0;
    if !converged && !separation {
        return Err(StatError::NotConverged(CONTEXT.into()));
    }
    let cov = inverse_spd(info.as_ref(), CONTEXT).ok();
    let z = norm_quantile(1.0 - alpha / 2.0);
    let coefficients = (0..p)
        .map(|j| {
            let se = cov.as_ref().map_or(f64::NAN, |c| c[(j, j)].sqrt());
            OddsCoefficient {
                name: d.names[j].clone(),
                estimate: beta[j],
                std_error: se,
                z: beta[j] / se,
                p_value: norm_two_sided(beta[j] / se),
                odds_ratio: beta[j].exp(),
                or_low: (beta[j] - z * se).exp(),
                or_high: (beta[j] + z * se).exp(),
            }
        })
        .collect();
    let rate = positives as f64 / n as f64;
    let null = positives as f64 * rate.ln() + (n - positives) as f64 * (1.0 - rate).ln();
    let k = (p - usize::from(d.intercept)) as f64;
    let lr = 2.0 * (ll - null);
    let prob: Vec<f64> = eta.iter().map(|e| 1.0 / (1.0 + (-e).exp())).collect();
    let (roc, auc) = roc_curve(&prob, &d.y);
    let thresholds = (0..=100)
        .map(|i| {
            let t = f64::from(i) / 100.0;
            let mut c = Threshold { threshold: t, tp: 0.0, fp: 0.0, tn: 0.0, fn_: 0.0 };
            for (p, y) in prob.iter().zip(&d.y) {
                match (*p >= t, *y == 1.0) {
                    (true, true) => c.tp += 1.0,
                    (true, false) => c.fp += 1.0,
                    (false, false) => c.tn += 1.0,
                    (false, true) => c.fn_ += 1.0,
                }
            }
            c
        })
        .collect();
    Ok(LogisticFit {
        coefficients,
        n,
        positives,
        log_likelihood: ll,
        null_log_likelihood: null,
        mcfadden: 1.0 - ll / null,
        lr_statistic: lr,
        lr_p_value: if k > 0.0 { chi2_sf(lr, k) } else { f64::NAN },
        aic: -2.0 * ll + 2.0 * p as f64,
        bic: -2.0 * ll + p as f64 * (n as f64).ln(),
        iterations,
        separation,
        probabilities: prob,
        auc,
        roc,
        thresholds,
    })
}

/// ROC curve (ties handled together) and its area.
pub fn roc_curve(score: &[f64], y: &[f64]) -> ((Vec<f64>, Vec<f64>), f64) {
    let mut order: Vec<usize> = (0..score.len()).collect();
    order.sort_by(|a, b| score[*b].total_cmp(&score[*a]));
    let pos = y.iter().filter(|v| **v == 1.0).count() as f64;
    let neg = y.len() as f64 - pos;
    let (mut tp, mut fp, mut auc) = (0.0, 0.0, 0.0);
    let (mut fx, mut ty) = (vec![0.0], vec![0.0]);
    let mut i = 0;
    while i < order.len() {
        let s = score[order[i]];
        let (tp0, fp0) = (tp, fp);
        while i < order.len() && score[order[i]] == s {
            if y[order[i]] == 1.0 {
                tp += 1.0;
            } else {
                fp += 1.0;
            }
            i += 1;
        }
        auc += (fp - fp0) * (tp + tp0) / 2.0;
        fx.push(fp / neg);
        ty.push(tp / pos);
    }
    ((fx, ty), auc / (pos * neg))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formula::Formula;
    use stataxis_core::{Column, Table};

    #[test]
    fn two_by_two_table_gives_the_sample_odds_ratio() {
        // 30/50 successes with x = 1 and 10/50 with x = 0: OR = 6.
        let x: Vec<f64> = (0..100).map(|i| f64::from(u8::from(i < 50))).collect();
        let y: Vec<f64> = (0..100).map(|i| f64::from(u8::from(i < 30 || (50..60).contains(&i)))).collect();
        let t = Table::new(vec![Column::numeric("x", x), Column::numeric("y", y)]);
        let d = Formula::parse("y ~ x").unwrap().design(&t).unwrap();
        let f = fit(&d, 0.0, 0.05).unwrap();
        assert!((f.coefficients[1].odds_ratio - 6.0).abs() < 1e-8);
        let se = (1.0 / 30.0 + 1.0 / 20.0 + 1.0 / 10.0 + 1.0 / 40.0f64).sqrt();
        assert!((f.coefficients[1].std_error - se).abs() < 1e-6);
        // AUC with a binary score: (sensitivity + specificity) / 2.
        assert!((f.auc - (0.75 + 40.0 / 60.0) / 2.0).abs() < 1e-12);
        let c = f.thresholds[50];
        assert_eq!((c.tp, c.fp, c.tn, c.fn_), (30.0, 20.0, 40.0, 10.0));
        let ridge = fit(&d, 5.0, 0.05).unwrap();
        assert!(ridge.coefficients[1].estimate < f.coefficients[1].estimate);
    }

    #[test]
    fn separation_and_invalid_response() {
        let t = Table::new(vec![
            Column::numeric("x", (0..20).map(f64::from).collect()),
            Column::numeric("y", (0..20).map(|i| f64::from(u8::from(i >= 10))).collect()),
        ]);
        let d = Formula::parse("y ~ x").unwrap().design(&t).unwrap();
        assert!(fit(&d, 0.0, 0.05).unwrap().separation);
        assert!(!fit(&d, 1.0, 0.05).unwrap().separation);
        let d = Formula::parse("x ~ y").unwrap().design(&t).unwrap();
        assert!(fit(&d, 0.0, 0.05).is_err());
    }
}
