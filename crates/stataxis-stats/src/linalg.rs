//! Thin, fallible wrappers around `faer`.

use stataxis_core::t;
use faer::linalg::solvers::{DenseSolveCore, Solve};
use faer::{Mat, MatRef, Side};
use stataxis_core::{Result, StatError};
use std::sync::Once;

/// Results must not depend on the number of cores, so the factorisations run
/// sequentially; parallelism lives at a higher level.
fn deterministic() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| faer::set_global_parallelism(faer::Par::Seq));
}

pub fn from_columns(cols: &[Vec<f64>]) -> Mat<f64> {
    deterministic();
    let n = cols.first().map_or(0, Vec::len);
    Mat::from_fn(n, cols.len(), |i, j| cols[j][i])
}

pub fn from_rows(rows: &[Vec<f64>]) -> Mat<f64> {
    deterministic();
    Mat::from_fn(rows.len(), rows.first().map_or(0, Vec::len), |i, j| rows[i][j])
}

pub fn column(values: &[f64]) -> Mat<f64> {
    deterministic();
    Mat::from_fn(values.len(), 1, |i, _| values[i])
}

pub fn to_vec(m: MatRef<'_, f64>, col: usize) -> Vec<f64> {
    (0..m.nrows()).map(|i| m[(i, col)]).collect()
}

/// Rejects matrices that are numerically rank deficient. The check is done on
/// the correlation scale so it does not depend on units.
fn check_spd(a: MatRef<'_, f64>, context: &str) -> Result<()> {
    let singular = || StatError::SingularMatrix(context.into());
    let n = a.nrows();
    let d: Vec<f64> = (0..n).map(|i| a[(i, i)]).collect();
    if d.iter().any(|v| !v.is_finite() || *v <= 0.0) {
        return Err(singular());
    }
    let scaled = Mat::from_fn(n, n, |i, j| a[(i, j)] / (d[i] * d[j]).sqrt());
    let llt = scaled.llt(Side::Lower).map_err(|_| singular())?;
    let l = llt.L();
    if (0..n).any(|i| l[(i, i)] < 1e-7) {
        return Err(singular());
    }
    Ok(())
}

/// Solves `A x = b` for a symmetric positive definite matrix.
pub fn solve_spd(a: MatRef<'_, f64>, b: MatRef<'_, f64>, context: &str) -> Result<Mat<f64>> {
    deterministic();
    check_spd(a, context)?;
    let llt = a
        .llt(Side::Lower)
        .map_err(|_| StatError::SingularMatrix(context.into()))?;
    Ok(llt.solve(b))
}

pub fn inverse_spd(a: MatRef<'_, f64>, context: &str) -> Result<Mat<f64>> {
    deterministic();
    check_spd(a, context)?;
    let llt = a
        .llt(Side::Lower)
        .map_err(|_| StatError::SingularMatrix(context.into()))?;
    Ok(llt.inverse())
}

/// Lower Cholesky factor.
pub fn cholesky(a: MatRef<'_, f64>, context: &str) -> Result<Mat<f64>> {
    deterministic();
    let llt = a
        .llt(Side::Lower)
        .map_err(|_| StatError::SingularMatrix(context.into()))?;
    let l = llt.L();
    Ok(Mat::from_fn(a.nrows(), a.nrows(), |i, j| if j <= i { l[(i, j)] } else { 0.0 }))
}

/// Solves a general square system.
pub fn solve(a: MatRef<'_, f64>, b: MatRef<'_, f64>, context: &str) -> Result<Mat<f64>> {
    deterministic();
    let x = a.full_piv_lu().solve(b);
    if (0..x.ncols()).any(|j| (0..x.nrows()).any(|i| !x[(i, j)].is_finite())) {
        return Err(StatError::SingularMatrix(context.into()));
    }
    Ok(x)
}

/// Eigenvalues (ascending) and eigenvectors of a symmetric matrix.
pub fn eigen_symmetric(a: MatRef<'_, f64>) -> Result<(Vec<f64>, Mat<f64>)> {
    deterministic();
    let e = a
        .self_adjoint_eigen(Side::Lower)
        .map_err(|_| StatError::NotConverged(t!("la descomposición espectral").into()))?;
    let s = e.S();
    Ok(((0..a.nrows()).map(|i| s[i]).collect(), e.U().to_owned()))
}

/// Ordinary least squares through the QR decomposition.
/// Returns the coefficients and `(X'X)^-1`.
pub fn least_squares(x: MatRef<'_, f64>, y: &[f64], context: &str) -> Result<(Vec<f64>, Mat<f64>)> {
    deterministic();
    let (n, p) = (x.nrows(), x.ncols());
    if n < p {
        return Err(StatError::insufficient(context, p, n));
    }
    // Column scaling makes the rank test unit-free.
    let scale: Vec<f64> = (0..p)
        .map(|j| (0..n).map(|i| x[(i, j)] * x[(i, j)]).sum::<f64>().sqrt())
        .collect();
    if scale.iter().any(|s| !s.is_finite() || *s == 0.0) {
        return Err(StatError::SingularMatrix(context.into()));
    }
    let xs = Mat::from_fn(n, p, |i, j| x[(i, j)] / scale[j]);
    let qr = xs.qr();
    let q = qr.compute_thin_Q();
    let r = qr.thin_R();
    let max = (0..p).map(|i| r[(i, i)].abs()).fold(0.0, f64::max);
    if (0..p).any(|i| r[(i, i)].abs() < max * 1e-10) {
        return Err(StatError::SingularMatrix(context.into()));
    }
    let mut rinv = Mat::<f64>::zeros(p, p);
    for j in 0..p {
        for i in (0..=j).rev() {
            let mut s = if i == j { 1.0 } else { 0.0 };
            for k in i + 1..=j {
                s -= r[(i, k)] * rinv[(k, j)];
            }
            rinv[(i, j)] = s / r[(i, i)];
        }
    }
    let qty: Vec<f64> = (0..p).map(|j| (0..n).map(|i| q[(i, j)] * y[i]).sum()).collect();
    let beta = (0..p)
        .map(|i| (i..p).map(|j| rinv[(i, j)] * qty[j]).sum::<f64>() / scale[i])
        .collect();
    let xtx_inv = Mat::from_fn(p, p, |i, j| {
        (i.max(j)..p).map(|k| rinv[(i, k)] * rinv[(j, k)]).sum::<f64>() / (scale[i] * scale[j])
    });
    Ok((beta, xtx_inv))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solves_and_inverts() {
        let a = from_rows(&[vec![4.0, 1.0], vec![1.0, 3.0]]);
        let x = solve_spd(a.as_ref(), column(&[1.0, 2.0]).as_ref(), "t").unwrap();
        assert!((x[(0, 0)] - 1.0 / 11.0).abs() < 1e-14 && (x[(1, 0)] - 7.0 / 11.0).abs() < 1e-14);
        let inv = inverse_spd(a.as_ref(), "t").unwrap();
        assert!((inv[(0, 1)] + 1.0 / 11.0).abs() < 1e-14);
    }

    #[test]
    fn detects_collinearity() {
        let x: Vec<f64> = (0..20).map(f64::from).collect();
        let twice: Vec<f64> = x.iter().map(|v| 2.0 * v + 1.0).collect();
        let m = from_columns(&[vec![1.0; 20], x.clone(), twice]);
        assert!(matches!(least_squares(m.as_ref(), &x, "t"), Err(StatError::SingularMatrix(_))));
        let s = from_rows(&[vec![1.0, 1.0], vec![1.0, 1.0]]);
        assert!(inverse_spd(s.as_ref(), "t").is_err());
    }

    #[test]
    fn exact_line_is_recovered() {
        let x: Vec<f64> = (0..10).map(f64::from).collect();
        let y: Vec<f64> = x.iter().map(|v| 3.0 - 2.0 * v).collect();
        let m = from_columns(&[vec![1.0; 10], x]);
        let (b, _) = least_squares(m.as_ref(), &y, "t").unwrap();
        assert!((b[0] - 3.0).abs() < 1e-12 && (b[1] + 2.0).abs() < 1e-12);
    }
}
