//! Contingency tables and association measures.

use stataxis_core::t;
use crate::dist::chi2_sf;
use stataxis_core::{Factor, Result, StatError};
use statrs::function::gamma::ln_gamma;

#[derive(Debug, Clone, PartialEq)]
pub struct CrossTab {
    pub rows: Vec<String>,
    pub cols: Vec<String>,
    pub counts: Vec<Vec<f64>>,
}

pub fn crosstab(row: &Factor, col: &Factor) -> Result<CrossTab> {
    if row.levels.len() > 200 || col.levels.len() > 200 {
        return Err(StatError::invalid(
            t!("La tabla cruzada tendría más de 200 categorías; elige variables con menos niveles."),
        ));
    }
    let mut counts = vec![vec![0.0; col.levels.len()]; row.levels.len()];
    for (r, c) in row.codes.iter().zip(&col.codes) {
        if let (Some(r), Some(c)) = (r, c) {
            counts[*r][*c] += 1.0;
        }
    }
    // Levels that only appear with missing partners would break expected counts.
    let keep_r: Vec<usize> = (0..counts.len()).filter(|i| counts[*i].iter().sum::<f64>() > 0.0).collect();
    let keep_c: Vec<usize> = (0..col.levels.len())
        .filter(|j| counts.iter().map(|r| r[*j]).sum::<f64>() > 0.0)
        .collect();
    if keep_r.len() < 2 || keep_c.len() < 2 {
        return Err(StatError::invalid(t!("Cada variable debe tener al menos dos categorías con datos.")));
    }
    Ok(CrossTab {
        rows: keep_r.iter().map(|i| row.levels[*i].clone()).collect(),
        cols: keep_c.iter().map(|j| col.levels[*j].clone()).collect(),
        counts: keep_r
            .iter()
            .map(|i| keep_c.iter().map(|j| counts[*i][*j]).collect())
            .collect(),
    })
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ChiSquare {
    pub statistic: f64,
    pub df: f64,
    pub p_value: f64,
    pub n: f64,
    pub cramers_v: f64,
    pub phi: f64,
    pub expected: Vec<Vec<f64>>,
    /// Adjusted standardised residuals.
    pub residuals: Vec<Vec<f64>>,
    /// Share of cells with an expected count below 5.
    pub low_expected_share: f64,
    pub min_expected: f64,
}

pub fn chi_square(counts: &[Vec<f64>]) -> Result<ChiSquare> {
    let rows: Vec<f64> = counts.iter().map(|r| r.iter().sum()).collect();
    let k = counts.first().map_or(0, Vec::len);
    let cols: Vec<f64> = (0..k).map(|j| counts.iter().map(|r| r[j]).sum()).collect();
    let n: f64 = rows.iter().sum();
    if rows.len() < 2 || k < 2 || rows.iter().chain(&cols).any(|v| *v <= 0.0) {
        return Err(StatError::invalid(t!("Cada fila y columna de la tabla debe contener observaciones.")));
    }
    let mut stat = 0.0;
    let mut expected = vec![vec![0.0; k]; rows.len()];
    let mut residuals = expected.clone();
    let (mut low, mut min_e) = (0.0, f64::INFINITY);
    for i in 0..rows.len() {
        for j in 0..k {
            let e = rows[i] * cols[j] / n;
            let d = counts[i][j] - e;
            stat += d * d / e;
            expected[i][j] = e;
            residuals[i][j] = d / (e * (1.0 - rows[i] / n) * (1.0 - cols[j] / n)).sqrt();
            min_e = f64::min(min_e, e);
            low += f64::from(u8::from(e < 5.0));
        }
    }
    let df = ((rows.len() - 1) * (k - 1)) as f64;
    Ok(ChiSquare {
        statistic: stat,
        df,
        p_value: chi2_sf(stat, df),
        n,
        cramers_v: (stat / (n * (rows.len().min(k) - 1) as f64)).sqrt(),
        phi: (stat / n).sqrt(),
        expected,
        residuals,
        low_expected_share: low / (rows.len() * k) as f64,
        min_expected: min_e,
    })
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct FisherExact {
    pub p_value: f64,
    pub odds_ratio: f64,
    pub ci_low: f64,
    pub ci_high: f64,
}

/// Two-sided Fisher exact test for a 2x2 table.
pub fn fisher_exact(counts: &[Vec<f64>]) -> Result<FisherExact> {
    if counts.len() != 2 || counts.iter().any(|r| r.len() != 2) {
        return Err(StatError::invalid(t!("El test exacto de Fisher requiere una tabla 2×2.")));
    }
    let (a, b, c, d) = (counts[0][0], counts[0][1], counts[1][0], counts[1][1]);
    let ln_choose = |n: f64, k: f64| ln_gamma(n + 1.0) - ln_gamma(k + 1.0) - ln_gamma(n - k + 1.0);
    let (r1, c1, n) = (a + b, a + c, a + b + c + d);
    let ln_p = |x: f64| ln_choose(c1, x) + ln_choose(n - c1, r1 - x) - ln_choose(n, r1);
    let observed = ln_p(a);
    let (lo, hi) = ((r1 + c1 - n).max(0.0) as u64, r1.min(c1) as u64);
    let p = (lo..=hi)
        .map(|x| ln_p(x as f64))
        .filter(|l| *l <= observed + 1e-7)
        .map(f64::exp)
        .sum::<f64>()
        .min(1.0);
    // Haldane-Anscombe correction only when a cell is empty.
    let h = if [a, b, c, d].contains(&0.0) { 0.5 } else { 0.0 };
    let (a, b, c, d) = (a + h, b + h, c + h, d + h);
    let or = a * d / (b * c);
    let se = (1.0 / a + 1.0 / b + 1.0 / c + 1.0 / d).sqrt();
    Ok(FisherExact {
        p_value: p,
        odds_ratio: or,
        ci_low: (or.ln() - 1.959964 * se).exp(),
        ci_high: (or.ln() + 1.959964 * se).exp(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tea_tasting() {
        // Fisher's lady tasting tea: two-sided p = 34/70.
        let r = fisher_exact(&[vec![3.0, 1.0], vec![1.0, 3.0]]).unwrap();
        assert!((r.p_value - 34.0 / 70.0).abs() < 1e-10);
        assert!((r.odds_ratio - 9.0).abs() < 1e-12);
    }

    #[test]
    fn chi_square_by_hand() {
        let r = chi_square(&[vec![10.0, 20.0], vec![20.0, 10.0]]).unwrap();
        assert!((r.statistic - 20.0 / 3.0).abs() < 1e-12);
        assert!((r.phi - 1.0 / 3.0).abs() < 1e-12 && (r.cramers_v - r.phi).abs() < 1e-12);
        // In a 2x2 table the squared adjusted residual equals the statistic.
        assert!((r.residuals[0][0].powi(2) - r.statistic).abs() < 1e-10);
        assert!(chi_square(&[vec![0.0, 0.0], vec![1.0, 2.0]]).is_err());
    }
}
