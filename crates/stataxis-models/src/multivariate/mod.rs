//! Multivariate methods beyond principal components: factor analysis,
//! discriminant functions, correspondences, canonical correlation and
//! partial least squares.

pub mod canonical;
pub mod correspondence;
pub mod discriminant;
pub mod factors;
pub mod partial;

use faer::{Mat, MatRef};
use stataxis_core::{t, tf, Cell, NumberFormat as Nf, Result, ResultTable, StatError, Table};
use stataxis_stats::descriptive::{mean, std_dev};
use stataxis_stats::linalg::{cholesky, eigen_symmetric};

/// Rows without missing values: their numbers and the values by column.
fn complete(t: &Table, columns: &[String], least: usize) -> Result<(Vec<usize>, Vec<Vec<f64>>)> {
    if columns.len() < least {
        return Err(StatError::invalid(tf!("Elige al menos {} variables numéricas.", least)));
    }
    let mut seen = columns.to_vec();
    seen.sort();
    seen.dedup();
    if seen.len() < columns.len() {
        return Err(StatError::invalid(t!("Hay una variable repetida.")));
    }
    let cols: Vec<&[f64]> = columns.iter().map(|c| t.numeric(c)).collect::<Result<_>>()?;
    let rows: Vec<usize> = (0..t.n_rows()).filter(|i| cols.iter().all(|c| c[*i].is_finite())).collect();
    let x: Vec<Vec<f64>> = cols.iter().map(|c| rows.iter().map(|i| c[*i]).collect()).collect();
    if rows.len() < columns.len() + 2 {
        return Err(StatError::insufficient(t!("el análisis"), columns.len() + 2, rows.len()));
    }
    for (c, name) in x.iter().zip(columns) {
        if !(std_dev(c) > 1e-12 * mean(c).abs()) {
            return Err(StatError::invalid(tf!("«{}» es constante en las filas usadas.", name)));
        }
    }
    Ok((rows, x))
}

fn standardized(x: &[Vec<f64>]) -> Vec<Vec<f64>> {
    x.iter()
        .map(|c| {
            let (m, s) = (mean(c), std_dev(c));
            c.iter().map(|v| (v - m) / s).collect()
        })
        .collect()
}

/// Products between the columns of two standardised tables, over `n - 1`.
fn cross(a: &[Vec<f64>], b: &[Vec<f64>]) -> Mat<f64> {
    let d = a[0].len() as f64 - 1.0;
    Mat::from_fn(a.len(), b.len(), |i, j| a[i].iter().zip(&b[j]).map(|(u, v)| u * v).sum::<f64>() / d)
}

/// Eigenvalues from largest to smallest with their vectors by column.
fn eigen(a: MatRef<'_, f64>) -> Result<(Vec<f64>, Mat<f64>)> {
    let (v, u) = eigen_symmetric(a)?;
    let p = v.len();
    Ok((v.into_iter().rev().collect(), Mat::from_fn(p, p, |i, j| u[(i, p - 1 - j)])))
}

/// `L^-1 b` with `L` lower triangular.
fn forward(l: MatRef<'_, f64>, b: MatRef<'_, f64>) -> Mat<f64> {
    let mut x = b.to_owned();
    for c in 0..b.ncols() {
        for i in 0..l.nrows() {
            let s: f64 = (0..i).map(|k| l[(i, k)] * x[(k, c)]).sum();
            x[(i, c)] = (x[(i, c)] - s) / l[(i, i)];
        }
    }
    x
}

/// `L^-T b` with `L` lower triangular.
fn backward(l: MatRef<'_, f64>, b: MatRef<'_, f64>) -> Mat<f64> {
    let (n, mut x) = (l.nrows(), b.to_owned());
    for c in 0..b.ncols() {
        for i in (0..n).rev() {
            let s: f64 = (i + 1..n).map(|k| l[(k, i)] * x[(k, c)]).sum();
            x[(i, c)] = (x[(i, c)] - s) / l[(i, i)];
        }
    }
    x
}

/// Cholesky factor, or an error that says what usually causes it.
fn root(a: MatRef<'_, f64>) -> Result<Mat<f64>> {
    let l = cholesky(a, t!("la matriz de covarianzas"))
        .map_err(|_| StatError::invalid(t!("Alguna variable es combinación lineal de las otras: quita las que repiten información.")))?;
    let largest = (0..l.nrows()).map(|i| l[(i, i)]).fold(0.0, f64::max);
    if (0..l.nrows()).any(|i| l[(i, i)] < 1e-7 * largest * a[(i, i)].sqrt() / a[(0, 0)].sqrt().max(1e-300)) {
        return Err(StatError::invalid(t!("Alguna variable es combinación lineal de las otras: quita las que repiten información.")));
    }
    Ok(l)
}

fn log_det(l: MatRef<'_, f64>) -> f64 {
    2.0 * (0..l.nrows()).map(|i| l[(i, i)].ln()).sum::<f64>()
}

/// Makes the largest entry of a vector positive, so that signs do not depend
/// on the decomposition.
fn sign(v: impl Iterator<Item = f64>) -> f64 {
    let top = v.fold(0.0f64, |a, b| if b.abs() > a.abs() + 1e-9 { b } else { a });
    if top < 0.0 { -1.0 } else { 1.0 }
}

/// Shows the columns from one onwards as percentages.
fn percent(mut t: ResultTable, columns: &[usize]) -> ResultTable {
    columns.iter().for_each(|c| t.columns[*c].format = Nf::Percent);
    t
}

/// A table with one row for each name and one column for each head.
fn grid(id: &str, title: &str, first: &str, rows: &[String], heads: &[String], value: impl Fn(usize, usize) -> Cell) -> ResultTable {
    let mut h = vec![(first, Nf::Auto)];
    h.extend(heads.iter().map(|s| (s.as_str(), Nf::Auto)));
    let mut out = ResultTable::new(id, title, &h);
    for (i, r) in rows.iter().enumerate() {
        let mut row: Vec<Cell> = vec![r.as_str().into()];
        row.extend((0..heads.len()).map(|j| value(i, j)));
        out.push(row);
    }
    out
}
