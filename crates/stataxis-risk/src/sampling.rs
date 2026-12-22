//! Uniform designs and Iman-Conover rank correlation.

use stataxis_core::t;
use faer::Mat;
use rayon::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::rng::{open_uniform, seeded_rng, shuffle};
use stataxis_core::{Result, StatError};
use stataxis_stats::dist::norm_quantile;
use stataxis_stats::linalg::{cholesky, eigen_symmetric};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SamplingMethod {
    /// Hipercubo latino: cubre cada distribución por estratos.
    #[default]
    LatinHypercube,
    /// Muestreo aleatorio simple.
    MonteCarlo,
}

/// Uniform variates by variable; every variable has its own random stream.
pub fn uniforms(n: usize, k: usize, method: SamplingMethod, seed: u64) -> Vec<Vec<f64>> {
    (0..k)
        .into_par_iter()
        .map(|j| {
            let mut rng = seeded_rng(seed, 1_000 + j as u64);
            match method {
                SamplingMethod::MonteCarlo => (0..n).map(|_| open_uniform(&mut rng)).collect(),
                SamplingMethod::LatinHypercube => {
                    let mut v: Vec<f64> = (0..n).map(|i| (i as f64 + open_uniform(&mut rng)) / n as f64).collect();
                    shuffle(&mut v, &mut rng);
                    v
                }
            }
        })
        .collect()
}

/// Validates a correlation matrix. When it is not positive definite, returns
/// the closest valid one obtained by clipping eigenvalues, and `true`.
pub fn repair_correlation(c: &[Vec<f64>]) -> Result<(Mat<f64>, bool)> {
    let k = c.len();
    if c.iter().any(|r| r.len() != k) {
        return Err(StatError::invalid(t!("La matriz de correlaciones debe ser cuadrada.")));
    }
    for i in 0..k {
        if (c[i][i] - 1.0).abs() > 1e-9 {
            return Err(StatError::invalid(t!("La diagonal de la matriz de correlaciones debe valer 1.")));
        }
        for j in 0..i {
            if !(c[i][j].abs() <= 1.0) || (c[i][j] - c[j][i]).abs() > 1e-9 {
                return Err(StatError::invalid(t!("Las correlaciones deben ser simétricas y estar entre -1 y 1.")));
            }
        }
    }
    let m = Mat::from_fn(k, k, |i, j| c[i][j]);
    let (values, vectors) = eigen_symmetric(m.as_ref())?;
    if values.iter().all(|v| *v > 1e-8) {
        return Ok((m, false));
    }
    let raw = Mat::from_fn(k, k, |i, j| (0..k).map(|e| vectors[(i, e)] * values[e].max(1e-6) * vectors[(j, e)]).sum::<f64>());
    Ok((Mat::from_fn(k, k, |i, j| raw[(i, j)] / (raw[(i, i)] * raw[(j, j)]).sqrt()), true))
}

/// Order that sorts `v` ascending.
fn argsort(v: &[f64]) -> Vec<usize> {
    let mut o: Vec<usize> = (0..v.len()).collect();
    o.sort_by(|a, b| v[*a].total_cmp(&v[*b]));
    o
}

/// Rearranges the columns so that their rank correlation approaches `target`,
/// leaving every marginal distribution untouched (Iman & Conover, 1982).
pub fn iman_conover(columns: &mut [Vec<f64>], target: &Mat<f64>, seed: u64) -> Result<()> {
    let k = columns.len();
    let n = columns.first().map_or(0, Vec::len);
    if k < 2 || n <= k + 1 {
        return Ok(());
    }
    let mut scores: Vec<f64> = (1..=n).map(|i| norm_quantile(i as f64 / (n + 1) as f64)).collect();
    let sd = (scores.iter().map(|s| s * s).sum::<f64>() / n as f64).sqrt();
    scores.iter_mut().for_each(|s| *s /= sd);
    let m: Vec<Vec<f64>> = (0..k)
        .into_par_iter()
        .map(|j| {
            let mut s = scores.clone();
            shuffle(&mut s, &mut seeded_rng(seed, 5_000 + j as u64));
            s
        })
        .collect();
    let e = Mat::from_fn(k, k, |i, j| if i == j { 1.0 } else { m[i].iter().zip(&m[j]).map(|(a, b)| a * b).sum::<f64>() / n as f64 });
    let f = cholesky(e.as_ref(), t!("la correlación de la muestra"))?;
    let p = cholesky(target.as_ref(), t!("la matriz de correlaciones"))?;
    // T = P F⁻¹, by forward substitution on the transposed system.
    let mut t = vec![vec![0.0; k]; k];
    for (i, row) in t.iter_mut().enumerate() {
        for j in (0..k).rev() {
            let s: f64 = (j + 1..k).map(|l| row[l] * f[(l, j)]).sum();
            row[j] = (p[(i, j)] - s) / f[(j, j)];
        }
    }
    columns.par_iter_mut().enumerate().for_each(|(j, column)| {
        let wanted: Vec<f64> = (0..n).map(|r| (0..k).map(|l| t[j][l] * m[l][r]).sum()).collect();
        let mut sorted = column.clone();
        sorted.sort_by(f64::total_cmp);
        for (rank, row) in argsort(&wanted).into_iter().enumerate() {
            column[row] = sorted[rank];
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use stataxis_stats::correlation::spearman;

    #[test]
    fn latin_hypercube_covers_every_stratum() {
        let u = uniforms(1_000, 2, SamplingMethod::LatinHypercube, 7);
        for c in &u {
            let mut seen = vec![false; 1_000];
            c.iter().for_each(|v| seen[(v * 1_000.0) as usize] = true);
            assert!(seen.iter().all(|s| *s));
        }
        assert!(spearman(&u[0], &u[1]).abs() < 0.1);
        assert_eq!(u, uniforms(1_000, 2, SamplingMethod::LatinHypercube, 7));
        assert_ne!(u, uniforms(1_000, 2, SamplingMethod::LatinHypercube, 8));
    }

    #[test]
    fn induces_the_requested_rank_correlation() {
        let mut c = uniforms(5_000, 3, SamplingMethod::LatinHypercube, 1);
        let before: Vec<Vec<f64>> = c.iter().map(|v| { let mut v = v.clone(); v.sort_by(f64::total_cmp); v }).collect();
        let target = vec![vec![1.0, 0.7, -0.4], vec![0.7, 1.0, 0.0], vec![-0.4, 0.0, 1.0]];
        let (m, repaired) = repair_correlation(&target).unwrap();
        assert!(!repaired);
        iman_conover(&mut c, &m, 1).unwrap();
        for i in 0..3 {
            for j in 0..i {
                assert!((spearman(&c[i], &c[j]) - target[i][j]).abs() < 0.03, "{i},{j}");
            }
            let mut after = c[i].clone();
            after.sort_by(f64::total_cmp);
            assert_eq!(after, before[i]);
        }
    }

    #[test]
    fn invalid_matrices() {
        let impossible = vec![vec![1.0, 0.9, -0.9], vec![0.9, 1.0, 0.9], vec![-0.9, 0.9, 1.0]];
        let (m, repaired) = repair_correlation(&impossible).unwrap();
        assert!(repaired && cholesky(m.as_ref(), "x").is_ok() && (m[(1, 1)] - 1.0).abs() < 1e-12);
        assert!(repair_correlation(&[vec![1.0, 0.2], vec![0.3, 1.0]]).is_err());
        assert!(repair_correlation(&[vec![1.0, 1.5], vec![1.5, 1.0]]).is_err());
        assert!(repair_correlation(&[vec![2.0]]).is_err());
    }
}
