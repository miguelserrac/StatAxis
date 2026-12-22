//! Normality tests and QQ plots.

use stataxis_core::t;
use crate::descriptive::{mean, sorted, std_dev};
use crate::dist::{chi2_sf, norm_cdf, norm_pdf, norm_quantile};
use stataxis_core::{Result, StatError};

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct TestStat {
    pub statistic: f64,
    pub p_value: f64,
}

fn poly(c: &[f64], x: f64) -> f64 {
    c.iter().rev().fold(0.0, |acc, v| acc * x + v)
}

/// Shapiro-Wilk W test, Royston (1995) approximation, valid for 3 <= n <= 5000.
pub fn shapiro_wilk(values: &[f64]) -> Result<TestStat> {
    let x = sorted(values);
    let n = x.len();
    if n < 3 {
        return Err(StatError::insufficient("Shapiro-Wilk", 3, n));
    }
    if n > 5000 {
        return Err(StatError::invalid(
            t!("Shapiro-Wilk solo es fiable hasta 5.000 observaciones; usa D'Agostino-Pearson."),
        ));
    }
    if x[0] == x[n - 1] {
        return Err(StatError::invalid(t!("Todos los valores son iguales: no se puede contrastar la normalidad.")));
    }
    let nf = n as f64;
    let half = n / 2;
    let mut a = vec![0.0; half];
    if n == 3 {
        a[0] = std::f64::consts::FRAC_1_SQRT_2;
    } else {
        let m: Vec<f64> = (1..=half)
            .map(|i| norm_quantile((i as f64 - 0.375) / (nf + 0.25)))
            .collect();
        let ssm = 2.0 * m.iter().map(|v| v * v).sum::<f64>();
        let rs = 1.0 / nf.sqrt();
        let a1 = poly(&[0.0, 0.221157, -0.147981, -2.07119, 4.434685, -2.706056], rs) - m[0] / ssm.sqrt();
        let (start, fac) = if n > 5 {
            let a2 = -m[1] / ssm.sqrt() + poly(&[0.0, 0.042981, -0.293762, -1.752461, 5.682633, -3.582633], rs);
            a[1] = a2;
            (
                2,
                ((ssm - 2.0 * m[0] * m[0] - 2.0 * m[1] * m[1])
                    / (1.0 - 2.0 * a1 * a1 - 2.0 * a2 * a2))
                    .sqrt(),
            )
        } else {
            (1, ((ssm - 2.0 * m[0] * m[0]) / (1.0 - 2.0 * a1 * a1)).sqrt())
        };
        a[0] = a1;
        for i in start..half {
            a[i] = -m[i] / fac;
        }
    }
    let b: f64 = (0..half).map(|i| a[i] * (x[n - 1 - i] - x[i])).sum();
    let mu = mean(&x);
    let ss: f64 = x.iter().map(|v| (v - mu) * (v - mu)).sum();
    let w = (b * b / ss).min(1.0);
    let p = if n == 3 {
        let stqr = 0.75f64.sqrt().asin();
        (6.0 / std::f64::consts::PI * (w.sqrt().asin() - stqr)).clamp(0.0, 1.0)
    } else {
        let mut y = (1.0 - w).ln();
        let ln_n = nf.ln();
        let (m, s) = if n <= 11 {
            let gamma = poly(&[-2.273, 0.459], nf);
            if y >= gamma {
                return Ok(TestStat { statistic: w, p_value: 1e-19 });
            }
            y = -(gamma - y).ln();
            (
                poly(&[0.544, -0.39978, 0.025054, -6.714e-4], nf),
                poly(&[1.3822, -0.77857, 0.062767, -0.0020322], nf).exp(),
            )
        } else {
            (
                poly(&[-1.5861, -0.31082, -0.083751, 0.0038915], ln_n),
                poly(&[-0.4803, -0.082676, 0.0030302], ln_n).exp(),
            )
        };
        norm_cdf(-(y - m) / s)
    };
    Ok(TestStat { statistic: w, p_value: p })
}

fn biased_moments(v: &[f64]) -> (f64, f64) {
    let n = v.len() as f64;
    let m = mean(v);
    let m2 = v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / n;
    let m3 = v.iter().map(|x| (x - m).powi(3)).sum::<f64>() / n;
    let m4 = v.iter().map(|x| (x - m).powi(4)).sum::<f64>() / n;
    (m3 / m2.powf(1.5), m4 / (m2 * m2))
}

pub fn jarque_bera(values: &[f64]) -> Result<TestStat> {
    let n = values.len();
    if n < 8 {
        return Err(StatError::insufficient("Jarque-Bera", 8, n));
    }
    let (s, k) = biased_moments(values);
    if !s.is_finite() {
        return Err(StatError::invalid(t!("La columna es constante: no se puede contrastar la normalidad.")));
    }
    let jb = n as f64 / 6.0 * (s * s + (k - 3.0).powi(2) / 4.0);
    Ok(TestStat { statistic: jb, p_value: chi2_sf(jb, 2.0) })
}

/// D'Agostino-Pearson omnibus test.
pub fn dagostino_pearson(values: &[f64]) -> Result<TestStat> {
    let len = values.len();
    if len < 20 {
        return Err(StatError::insufficient("D'Agostino-Pearson", 20, len));
    }
    let (g1, b2) = biased_moments(values);
    if !g1.is_finite() {
        return Err(StatError::invalid(t!("La columna es constante: no se puede contrastar la normalidad.")));
    }
    let n = len as f64;
    let y = g1 * ((n + 1.0) * (n + 3.0) / (6.0 * (n - 2.0))).sqrt();
    let beta2 = 3.0 * (n * n + 27.0 * n - 70.0) * (n + 1.0) * (n + 3.0)
        / ((n - 2.0) * (n + 5.0) * (n + 7.0) * (n + 9.0));
    let w2 = -1.0 + (2.0 * (beta2 - 1.0)).sqrt();
    let delta = 1.0 / (0.5 * w2.ln()).sqrt();
    let alpha = (2.0 / (w2 - 1.0)).sqrt();
    let z1 = delta * (y / alpha).asinh();
    let e = 3.0 * (n - 1.0) / (n + 1.0);
    let var = 24.0 * n * (n - 2.0) * (n - 3.0) / ((n + 1.0).powi(2) * (n + 3.0) * (n + 5.0));
    let x = (b2 - e) / var.sqrt();
    let sb = 6.0 * (n * n - 5.0 * n + 2.0) / ((n + 7.0) * (n + 9.0))
        * (6.0 * (n + 3.0) * (n + 5.0) / (n * (n - 2.0) * (n - 3.0))).sqrt();
    let a = 6.0 + 8.0 / sb * (2.0 / sb + (1.0 + 4.0 / (sb * sb)).sqrt());
    let t = (1.0 - 2.0 / a) / (1.0 + x * (2.0 / (a - 4.0)).sqrt());
    let z2 = (1.0 - 2.0 / (9.0 * a) - t.cbrt()) / (2.0 / (9.0 * a)).sqrt();
    let k2 = z1 * z1 + z2 * z2;
    Ok(TestStat { statistic: k2, p_value: chi2_sf(k2, 2.0) })
}

/// Best available test for the sample size, with its name.
pub fn recommended(values: &[f64]) -> Result<(&'static str, TestStat)> {
    if values.len() <= 5000 {
        Ok(("Shapiro-Wilk", shapiro_wilk(values)?))
    } else {
        Ok(("D'Agostino-Pearson", dagostino_pearson(values)?))
    }
}

pub struct QqPlot {
    pub theoretical: Vec<f64>,
    pub sample: Vec<f64>,
    pub line: Vec<f64>,
    pub lower: Vec<f64>,
    pub upper: Vec<f64>,
}

/// Normal QQ plot with a pointwise 95% band based on the asymptotic standard
/// error of the order statistics.
pub fn qq_plot(values: &[f64]) -> QqPlot {
    let sample = sorted(values);
    let n = sample.len() as f64;
    let (m, s) = (mean(&sample), std_dev(&sample));
    let mut out = QqPlot {
        theoretical: Vec::with_capacity(sample.len()),
        line: Vec::with_capacity(sample.len()),
        lower: Vec::with_capacity(sample.len()),
        upper: Vec::with_capacity(sample.len()),
        sample,
    };
    for i in 1..=out.sample.len() {
        let p = (i as f64 - 0.375) / (n + 0.25);
        let z = norm_quantile(p);
        let se = s / norm_pdf(z) * (p * (1.0 - p) / n).sqrt();
        let fit = m + s * z;
        out.theoretical.push(z);
        out.line.push(fit);
        out.lower.push(fit - 1.959964 * se);
        out.upper.push(fit + 1.959964 * se);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const WEIGHTS: [f64; 11] = [148.0, 154.0, 158.0, 160.0, 161.0, 162.0, 166.0, 170.0, 182.0, 195.0, 236.0];

    #[test]
    fn shapiro_reference() {
        // Reference: classic example of Shapiro & Wilk (1965); W = 0.79.
        let r = shapiro_wilk(&WEIGHTS).unwrap();
        assert!((r.statistic - 0.7888).abs() < 5e-4, "{r:?}");
        assert!((r.p_value - 0.0067).abs() < 3e-4, "{r:?}");
    }

    #[test]
    fn normal_scores_are_accepted_and_exponential_rejected() {
        let z: Vec<f64> = (1..=200).map(|i| norm_quantile(f64::from(i) / 201.0)).collect();
        let e: Vec<f64> = (1..=200).map(|i| -(1.0 - f64::from(i) / 201.0).ln()).collect();
        for test in [shapiro_wilk, jarque_bera, dagostino_pearson] {
            assert!(test(&z).unwrap().p_value > 0.2);
            assert!(test(&e).unwrap().p_value < 1e-3);
        }
        let q = qq_plot(&z);
        assert!(q.sample.iter().zip(&q.lower).zip(&q.upper).all(|((s, l), u)| s >= l && s <= u));
    }

    #[test]
    fn degenerate_inputs_fail_cleanly() {
        assert!(shapiro_wilk(&[1.0, 1.0, 1.0, 1.0]).is_err());
        assert!(shapiro_wilk(&[1.0]).is_err());
        assert!(jarque_bera(&[2.0; 30]).is_err());
    }
}
