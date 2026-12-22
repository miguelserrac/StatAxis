//! Autocorrelation, unit root and portmanteau tests.

use stataxis_core::t;
use stataxis_core::{Result, StatError};
use stataxis_stats::descriptive::mean;
use stataxis_stats::dist::{chi2_sf, norm_cdf};
use stataxis_stats::linalg::{from_columns, least_squares};

/// Sample autocorrelations for lags `0..=lags` (biased estimator).
pub fn acf(y: &[f64], lags: usize) -> Vec<f64> {
    let m = mean(y);
    let c0: f64 = y.iter().map(|v| (v - m).powi(2)).sum();
    (0..=lags.min(y.len().saturating_sub(1)))
        .map(|k| {
            if c0 == 0.0 {
                return f64::NAN;
            }
            y[k..].iter().zip(y).map(|(a, b)| (a - m) * (b - m)).sum::<f64>() / c0
        })
        .collect()
}

/// Partial autocorrelations through the Durbin-Levinson recursion.
pub fn pacf(y: &[f64], lags: usize) -> Vec<f64> {
    let r = acf(y, lags);
    let k = r.len() - 1;
    let mut out = vec![1.0];
    let mut phi: Vec<f64> = Vec::new();
    let mut v = 1.0;
    for m in 1..=k {
        let num = r[m] - phi.iter().enumerate().map(|(j, p)| p * r[m - 1 - j]).sum::<f64>();
        let a = num / v;
        let prev = phi.clone();
        for (j, p) in phi.iter_mut().enumerate() {
            *p -= a * prev[m - 2 - j];
        }
        phi.push(a);
        v *= 1.0 - a * a;
        out.push(a);
    }
    out
}

#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct Portmanteau {
    pub lags: usize,
    pub statistic: f64,
    pub p_value: f64,
}

/// Ljung-Box test. `fitted` is the number of ARMA parameters estimated.
pub fn ljung_box(e: &[f64], lags: usize, fitted: usize) -> Portmanteau {
    let n = e.len() as f64;
    let r = acf(e, lags);
    let q = n * (n + 2.0) * r.iter().enumerate().skip(1).map(|(k, r)| r * r / (n - k as f64)).sum::<f64>();
    let df = lags.saturating_sub(fitted).max(1);
    Portmanteau { lags, statistic: q, p_value: chi2_sf(q, df as f64) }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct UnitRoot {
    pub statistic: f64,
    pub p_value: f64,
    pub lags: usize,
    /// Critical values at 1%, 5% and 10%.
    pub critical: [f64; 3],
}

fn horner(c: &[f64], x: f64) -> f64 {
    c.iter().rev().fold(0.0, |a, v| a * x + v)
}

/// MacKinnon (1994) approximate p-value of the Dickey-Fuller statistic.
fn mackinnon_p(tau: f64, trend: bool) -> f64 {
    let (max, min, star, small, large) = if trend {
        (0.7, -16.18, -2.89, [3.2512, 1.6047, 0.049588], [2.5261, 0.61654, -0.37956, -0.060285])
    } else {
        (2.74, -18.83, -1.61, [2.1659, 1.4412, 0.038269], [1.7339, 0.93202, -0.12745, -0.010368])
    };
    if tau > max {
        1.0
    } else if tau < min {
        0.0
    } else if tau <= star {
        norm_cdf(horner(&small, tau))
    } else {
        norm_cdf(horner(&large, tau))
    }
}

struct Regression {
    t: f64,
    aic: f64,
}

/// `Δy_t` on `y_{t-1}`, `lags` lagged differences and deterministic terms,
/// skipping the first `skip` differences.
fn adf_regression(y: &[f64], lags: usize, skip: usize, trend: bool) -> Result<Regression> {
    let dy: Vec<f64> = y.windows(2).map(|w| w[1] - w[0]).collect();
    let target = &dy[skip..];
    let n = target.len();
    let mut cols = vec![y[skip..y.len() - 1].to_vec()];
    for l in 1..=lags {
        cols.push(dy[skip - l..dy.len() - l].to_vec());
    }
    cols.push(vec![1.0; n]);
    if trend {
        cols.push((1..=n).map(|i| i as f64).collect());
    }
    let x = from_columns(&cols);
    let (b, inv) = least_squares(x.as_ref(), target, t!("el test ADF"))?;
    let rss: f64 = (0..n)
        .map(|i| (target[i] - b.iter().enumerate().map(|(j, b)| b * x[(i, j)]).sum::<f64>()).powi(2))
        .sum();
    let (nf, p) = (n as f64, cols.len() as f64);
    Ok(Regression {
        t: b[0] / (rss / (nf - p) * inv[(0, 0)]).sqrt(),
        aic: nf * ((2.0 * std::f64::consts::PI * rss / nf).ln() + 1.0) + 2.0 * p,
    })
}

/// Augmented Dickey-Fuller test with the lag chosen by AIC.
/// Null hypothesis: the series has a unit root.
pub fn adf(y: &[f64], trend: bool) -> Result<UnitRoot> {
    let n = y.len();
    if n < 12 {
        return Err(StatError::insufficient(t!("el test ADF"), 12, n));
    }
    let terms = 1 + usize::from(trend);
    let max = ((12.0 * (n as f64 / 100.0).powf(0.25)).ceil() as usize).min(n / 2 - terms - 1);
    let mut best = (0, f64::INFINITY);
    for l in 0..=max {
        let r = adf_regression(y, l, max, trend)?;
        if r.aic < best.1 {
            best = (l, r.aic);
        }
    }
    let r = adf_regression(y, best.0, best.0, trend)?;
    let nobs = (n - 1 - best.0) as f64;
    let table: [[f64; 4]; 3] = if trend {
        [[-3.95877, -9.0531, -28.428, -134.155], [-3.41049, -4.3904, -9.036, -45.374], [-3.12705, -2.5856, -3.925, -22.380]]
    } else {
        [[-3.43035, -6.5393, -16.786, -79.433], [-2.86154, -2.8903, -4.234, -40.040], [-2.56677, -1.5384, -2.809, 0.0]]
    };
    Ok(UnitRoot {
        statistic: r.t,
        p_value: mackinnon_p(r.t, trend),
        lags: best.0,
        critical: table.map(|c| horner(&c, 1.0 / nobs)),
    })
}

/// KPSS test with the Hobijn et al. automatic bandwidth.
/// Null hypothesis: the series is (trend) stationary. The p-value is
/// interpolated in the published table, hence limited to [0.01, 0.1].
pub fn kpss(y: &[f64], trend: bool) -> Result<UnitRoot> {
    let n = y.len();
    if n < 12 {
        return Err(StatError::insufficient(t!("el test KPSS"), 12, n));
    }
    let nf = n as f64;
    let e: Vec<f64> = if trend {
        let x = from_columns(&[vec![1.0; n], (1..=n).map(|i| i as f64).collect()]);
        let (b, _) = least_squares(x.as_ref(), y, t!("el test KPSS"))?;
        (0..n).map(|i| y[i] - b[0] - b[1] * (i + 1) as f64).collect()
    } else {
        let m = mean(y);
        y.iter().map(|v| v - m).collect()
    };
    let cross = |k: usize| e[k..].iter().zip(&e).map(|(a, b)| a * b).sum::<f64>();
    let mut s0 = cross(0) / nf;
    if s0 <= 0.0 {
        return Err(StatError::invalid(t!("La serie es constante: no se puede contrastar la estacionariedad.")));
    }
    let mut s1 = 0.0;
    for k in 1..=(nf.powf(2.0 / 9.0) as usize) {
        let c = cross(k) / (nf / 2.0);
        s0 += c;
        s1 += k as f64 * c;
    }
    let lags = ((1.1447 * ((s1 / s0).powi(2)).cbrt() * nf.cbrt()) as usize).min(n - 1);
    let mut lrv = cross(0);
    for k in 1..=lags {
        lrv += 2.0 * cross(k) * (1.0 - k as f64 / (lags as f64 + 1.0));
    }
    lrv /= nf;
    let mut acc = 0.0;
    let eta: f64 = e
        .iter()
        .map(|v| {
            acc += v;
            acc * acc
        })
        .sum::<f64>()
        / (nf * nf);
    let stat = eta / lrv;
    let crit = if trend { [0.119, 0.146, 0.176, 0.216] } else { [0.347, 0.463, 0.574, 0.739] };
    let pv = [0.10, 0.05, 0.025, 0.01];
    let p = if stat <= crit[0] {
        0.10
    } else if stat >= crit[3] {
        0.01
    } else {
        let i = (0..3).find(|i| stat <= crit[i + 1]).unwrap_or(2);
        pv[i] + (pv[i + 1] - pv[i]) * (stat - crit[i]) / (crit[i + 1] - crit[i])
    };
    Ok(UnitRoot { statistic: stat, p_value: p, lags, critical: [crit[3], crit[1], crit[0]] })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acf_and_pacf_of_an_ar1() {
        let mut rng = stataxis_core::seeded_rng(1, 0);
        let mut y = vec![0.0f64];
        for i in 1..4_000 {
            y.push(0.7 * y[i - 1] + stataxis_core::rng::open_uniform(&mut rng) - 0.5);
        }
        let (a, p) = (acf(&y, 5), pacf(&y, 5));
        assert_eq!(a[0], 1.0);
        assert!((a[1] - 0.7).abs() < 0.05 && (p[1] - a[1]).abs() < 1e-12);
        assert!((p[2] - (a[2] - a[1] * a[1]) / (1.0 - a[1] * a[1])).abs() < 1e-10);
        assert!(p[3].abs() < 0.06);
        assert!(ljung_box(&y, 10, 0).p_value < 1e-10);
        assert!(adf(&y, false).unwrap().p_value < 0.01);
        assert!(adf(&[1.0, 2.0], false).is_err());
    }

    #[test]
    fn mackinnon_reference_points() {
        // The 5% asymptotic critical value must map close to p = 0.05.
        assert!((mackinnon_p(-2.86154, false) - 0.05).abs() < 1e-3);
        assert!((mackinnon_p(-3.41049, true) - 0.05).abs() < 1e-3);
    }
}
