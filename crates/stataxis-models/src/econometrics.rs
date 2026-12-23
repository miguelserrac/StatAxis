//! Specification tests of a regression: White, Breusch-Godfrey, RESET, Chow
//! and the stability of the coefficients over time.

use faer::Mat;
use stataxis_core::{t, Result, StatError};
use stataxis_stats::dist::{chi2_sf, f_sf};
use stataxis_stats::linalg::{from_columns, least_squares};

/// Statistic, degrees of freedom (the second one only in F tests) and p.
#[derive(Debug, Clone, Copy)]
pub struct Test {
    pub statistic: f64,
    pub df: f64,
    pub df2: Option<f64>,
    pub p_value: f64,
}

impl Test {
    fn chi(statistic: f64, df: f64) -> Self {
        Self { statistic, df, df2: None, p_value: chi2_sf(statistic, df) }
    }

    fn f(statistic: f64, df: f64, df2: f64) -> Self {
        Self { statistic, df, df2: Some(df2), p_value: f_sf(statistic, df, df2) }
    }
}

type Columns = Vec<Vec<f64>>;

/// Residuals of `y` on the columns.
pub fn residuals(cols: &Columns, y: &[f64]) -> Result<Vec<f64>> {
    let x = from_columns(cols);
    let (b, _) = least_squares(x.as_ref(), y, t!("la regresión auxiliar"))?;
    Ok(y.iter().enumerate().map(|(i, y)| y - b.iter().enumerate().map(|(j, b)| b * x[(i, j)]).sum::<f64>()).collect())
}

fn squares(e: &[f64]) -> f64 {
    e.iter().map(|v| v * v).sum()
}

/// Keeps the columns that are not a combination of the previous ones.
pub fn independent(cols: Columns) -> Columns {
    let mut basis: Columns = Vec::new();
    let mut kept = Columns::new();
    for c in cols {
        let size = squares(&c).sqrt();
        if size <= 0.0 || !size.is_finite() {
            continue;
        }
        let mut r: Vec<f64> = c.iter().map(|v| v / size).collect();
        // Twice, to remove what rounding leaves behind.
        for _ in 0..2 {
            for b in &basis {
                let d: f64 = r.iter().zip(b).map(|(a, b)| a * b).sum();
                r.iter_mut().zip(b).for_each(|(a, b)| *a -= d * b);
            }
        }
        let left = squares(&r).sqrt();
        if left > 1e-8 {
            basis.push(r.iter().map(|v| v / left).collect());
            kept.push(c);
        }
    }
    kept
}

fn r_squared(cols: &Columns, y: &[f64]) -> Result<f64> {
    let m = y.iter().sum::<f64>() / y.len() as f64;
    let total: f64 = y.iter().map(|v| (v - m).powi(2)).sum();
    Ok(1.0 - squares(&residuals(cols, y)?) / total)
}

/// White's general test of heteroscedasticity: squared residuals on the
/// regressors, their squares and their products. The first column is the
/// constant.
pub fn white(cols: &Columns, e: &[f64]) -> Result<Test> {
    let mut all = Columns::new();
    for i in 0..cols.len() {
        all.extend(cols[i..].iter().map(|c| cols[i].iter().zip(c).map(|(a, b)| a * b).collect::<Vec<f64>>()));
    }
    let all = independent(all);
    if all.len() < 2 || all.len() + 5 > e.len() {
        return Err(StatError::insufficient(t!("el contraste de White"), all.len() + 5, e.len()));
    }
    let sq: Vec<f64> = e.iter().map(|v| v * v).collect();
    Ok(Test::chi(e.len() as f64 * r_squared(&all, &sq)?, all.len() as f64 - 1.0))
}

/// Breusch-Godfrey test of autocorrelation up to `lags`.
pub fn breusch_godfrey(cols: &Columns, e: &[f64], lags: usize) -> Result<Test> {
    let mut all = cols.clone();
    all.extend((1..=lags).map(|l| (0..e.len()).map(|i| if i < l { 0.0 } else { e[i - l] }).collect::<Vec<f64>>()));
    Ok(Test::chi(e.len() as f64 * r_squared(&all, e)?, lags as f64))
}

/// Ramsey's RESET: do the square and the cube of the prediction add anything?
pub fn reset(cols: &Columns, y: &[f64]) -> Result<Test> {
    let e = residuals(cols, y)?;
    let f: Vec<f64> = y.iter().zip(&e).map(|(y, e)| y - e).collect();
    // The centred prediction keeps its powers apart from each other.
    let m = f.iter().sum::<f64>() / f.len() as f64;
    let mut all = cols.clone();
    all.extend([2, 3].map(|k| f.iter().map(|v| (v - m).powi(k)).collect::<Vec<f64>>()));
    let all = independent(all);
    let extra = all.len() - cols.len();
    if extra == 0 || all.len() >= y.len() {
        return Err(StatError::SingularMatrix(t!("el contraste RESET").into()));
    }
    let (r0, r1) = (squares(&e), squares(&residuals(&all, y)?));
    let (d1, d2) = (extra as f64, (y.len() - all.len()) as f64);
    Ok(Test::f((r0 - r1) / d1 / (r1 / d2), d1, d2))
}

/// Chow test: are the coefficients the same in the two groups of rows?
pub fn chow(cols: &Columns, y: &[f64], second: &[bool]) -> Result<Test> {
    let k = cols.len();
    let n = y.len();
    let mut separate = 0.0;
    for side in [false, true] {
        let keep: Vec<usize> = (0..n).filter(|i| second[*i] == side).collect();
        if keep.len() <= k {
            return Err(StatError::insufficient(t!("cada parte del contraste de Chow"), k + 1, keep.len()));
        }
        let part: Columns = cols.iter().map(|c| keep.iter().map(|i| c[*i]).collect()).collect();
        separate += squares(&residuals(&part, &keep.iter().map(|i| y[*i]).collect::<Vec<_>>())?);
    }
    let (d1, d2) = (k as f64, (n - 2 * k) as f64);
    Ok(Test::f((squares(&residuals(cols, y)?) - separate) / d1 / (separate / d2), d1, d2))
}

/// Chow statistic of every possible break in the central part of the sample
/// (15 % is left at each side): `(position, F)`.
pub fn breaks(cols: &Columns, y: &[f64]) -> Vec<(usize, f64)> {
    let n = y.len();
    let edge = (0.15 * n as f64).ceil().max(cols.len() as f64 + 1.0) as usize;
    // Long samples are explored at a few hundred positions.
    let step = (n / 400).max(1);
    (edge..=n.saturating_sub(edge)).step_by(step).filter_map(|b| chow(cols, y, &(0..n).map(|i| i >= b).collect::<Vec<_>>()).ok().map(|t| (b, t.statistic))).collect()
}

/// Cumulative sum of the OLS residuals (Ploberger and Krämer, 1992): the
/// path, its largest absolute value and the p-value.
pub fn cusum(e: &[f64], parameters: usize) -> (Vec<f64>, f64, f64) {
    let n = e.len() as f64;
    let s = (squares(e) / (n - parameters as f64) * n).sqrt();
    let mut sum = 0.0;
    let path: Vec<f64> = e
        .iter()
        .map(|v| {
            sum += v / s;
            sum
        })
        .collect();
    let top = path.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    // Limit distribution of Kolmogorov.
    let p = 2.0 * (1..=100).map(|k| (if k % 2 == 1 { 1.0 } else { -1.0 }) * (-2.0 * f64::from(k * k) * top * top).exp()).sum::<f64>();
    (path, top, if top < 0.2 { 1.0 } else { p.clamp(0.0, 1.0) })
}

/// Columns of a design matrix.
pub fn columns(x: &Mat<f64>) -> Columns {
    (0..x.ncols()).map(|j| (0..x.nrows()).map(|i| x[(i, j)]).collect()).collect()
}
