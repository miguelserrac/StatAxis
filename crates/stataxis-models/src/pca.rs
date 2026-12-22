//! Principal component analysis through the SVD.

use stataxis_core::t;
use faer::Mat;
use stataxis_core::{Result, StatError};
use stataxis_stats::descriptive::{mean, std_dev};

#[derive(Debug, Clone, serde::Serialize)]
pub struct Pca {
    pub explained: Vec<f64>,
    pub ratio: Vec<f64>,
    /// Unit eigenvectors: `loadings[component][variable]`.
    pub loadings: Vec<Vec<f64>>,
    /// `scores[component][row]`.
    pub scores: Vec<Vec<f64>>,
}

/// `x` holds the variables by column.
pub fn pca(x: &[Vec<f64>], standardize: bool) -> Result<Pca> {
    let p = x.len();
    let n = x.first().map_or(0, Vec::len);
    if p < 2 {
        return Err(StatError::invalid(t!("El PCA necesita al menos dos variables numéricas.")));
    }
    if n < 3 {
        return Err(StatError::insufficient(t!("el PCA"), 3, n));
    }
    let mut cols = Vec::with_capacity(p);
    for c in x {
        let (m, s) = (mean(c), std_dev(c));
        if s <= 0.0 || s.is_nan() {
            return Err(StatError::invalid(t!("Alguna variable es constante; quítala del PCA.")));
        }
        let s = if standardize { s } else { 1.0 };
        cols.push(c.iter().map(|v| (v - m) / s).collect::<Vec<f64>>());
    }
    let z: Mat<f64> = stataxis_stats::linalg::from_columns(&cols);
    let svd = z.thin_svd().map_err(|_| StatError::NotConverged(t!("la descomposición SVD").into()))?;
    let (s, v) = (svd.S(), svd.V());
    let k = n.min(p);
    let explained: Vec<f64> = (0..k).map(|i| s[i] * s[i] / (n - 1) as f64).collect();
    let total: f64 = explained.iter().sum();
    let mut loadings = Vec::with_capacity(k);
    let mut scores = Vec::with_capacity(k);
    for c in 0..k {
        let mut l: Vec<f64> = (0..p).map(|j| v[(j, c)]).collect();
        // Fixes the sign so results do not depend on the SVD implementation.
        let pivot = l.iter().copied().fold(0.0f64, |a, b| if b.abs() > a.abs() + 1e-12 { b } else { a });
        if pivot < 0.0 {
            l.iter_mut().for_each(|v| *v = -*v);
        }
        scores.push((0..n).map(|i| l.iter().enumerate().map(|(j, w)| w * z[(i, j)]).sum()).collect());
        loadings.push(l);
    }
    Ok(Pca {
        ratio: explained.iter().map(|v| v / total).collect(),
        explained,
        loadings,
        scores,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_variables_have_closed_form() {
        // Standardised pair with correlation r: eigenvalues 1 ± r.
        let a: Vec<f64> = (0..50).map(|i| (f64::from(i) * 0.9).sin()).collect();
        let b: Vec<f64> = a.iter().enumerate().map(|(i, v)| v + 0.5 * (i as f64 * 1.7).cos()).collect();
        let r = stataxis_stats::correlation::pearson(&a, &b);
        let f = pca(&[a, b], true).unwrap();
        assert!((f.explained[0] - (1.0 + r)).abs() < 1e-10 && (f.explained[1] - (1.0 - r)).abs() < 1e-10);
        assert!((f.loadings[0][0] - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-10);
        assert!((stataxis_stats::descriptive::variance(&f.scores[0]) - f.explained[0]).abs() < 1e-10);
        assert!(pca(&[vec![1.0; 5], vec![1.0, 2.0, 3.0, 4.0, 5.0]], true).is_err());
    }
}
