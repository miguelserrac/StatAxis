//! Rank-based tests.

use stataxis_core::t;
use crate::descriptive::{median, ranks};
use crate::dist::{bonferroni, chi2_sf, holm, norm_cdf, norm_two_sided};
use stataxis_core::{Result, StatError};
use statrs::function::gamma::ln_gamma;

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct RankTest {
    pub statistic: f64,
    pub z: f64,
    pub p_value: f64,
    pub exact: bool,
    /// Rank-biserial correlation.
    pub effect: f64,
    pub median_difference: f64,
}

/// Number of subsets for every achievable rank sum, used for exact p-values.
fn rank_sum_counts(n: usize, m: usize) -> Vec<f64> {
    // counts[k][s]: subsets of size k with Mann-Whitney U = s.
    let max = n * m;
    let mut counts = vec![vec![0.0; max + 1]; n + 1];
    counts[0][0] = 1.0;
    for r in 1..=n + m {
        for k in (1..=n.min(r)).rev() {
            // Choosing item r as the k-th smallest adds r - k to U.
            let add = r - k;
            if add > max {
                continue;
            }
            for s in (add..=max).rev() {
                let v = counts[k - 1][s - add];
                if v != 0.0 {
                    counts[k][s] += v;
                }
            }
        }
    }
    counts.swap_remove(n)
}

/// Mann-Whitney U. Exact for small samples without ties.
pub fn mann_whitney(a: &[f64], b: &[f64]) -> Result<RankTest> {
    for g in [a, b] {
        if g.is_empty() {
            return Err(StatError::insufficient("Mann-Whitney", 1, 0));
        }
    }
    let all: Vec<f64> = a.iter().chain(b).copied().collect();
    let (r, ties) = ranks(&all);
    let (na, nb) = (a.len() as f64, b.len() as f64);
    let n = na + nb;
    let u = r[..a.len()].iter().sum::<f64>() - na * (na + 1.0) / 2.0;
    let mu = na * nb / 2.0;
    let sigma = (na * nb / 12.0 * ((n + 1.0) - ties / (n * (n - 1.0)))).sqrt();
    if sigma <= 0.0 || sigma.is_nan() {
        return Err(StatError::invalid(t!("Todos los valores son iguales: Mann-Whitney no está definido.")));
    }
    let z = (u - mu - 0.5 * (u - mu).signum() * f64::from(u8::from(u != mu))) / sigma;
    let exact = ties == 0.0 && a.len() <= 30 && b.len() <= 30;
    let p = if exact {
        let counts = rank_sum_counts(a.len(), b.len());
        let total: f64 = counts.iter().sum();
        let lo = u.min(na * nb - u) as usize;
        (2.0 * counts[..=lo].iter().sum::<f64>() / total).min(1.0)
    } else {
        norm_two_sided(z)
    };
    Ok(RankTest {
        statistic: u,
        z,
        p_value: p,
        exact,
        effect: 2.0 * u / (na * nb) - 1.0,
        median_difference: median(a) - median(b),
    })
}

/// Wilcoxon signed-rank test on paired samples. Zero differences are dropped.
pub fn wilcoxon(a: &[f64], b: &[f64]) -> Result<RankTest> {
    let d: Vec<f64> = a.iter().zip(b).map(|(x, y)| x - y).filter(|v| *v != 0.0).collect();
    if d.len() < 5 {
        return Err(StatError::insufficient(t!("Wilcoxon (diferencias no nulas)"), 5, d.len()));
    }
    let abs: Vec<f64> = d.iter().map(|v| v.abs()).collect();
    let (r, ties) = ranks(&abs);
    let n = d.len() as f64;
    let plus: f64 = d.iter().zip(&r).filter(|(d, _)| **d > 0.0).map(|(_, r)| r).sum();
    let total = n * (n + 1.0) / 2.0;
    let minus = total - plus;
    let w = plus.min(minus);
    let mu = total / 2.0;
    let sigma = (n * (n + 1.0) * (2.0 * n + 1.0) / 24.0 - ties / 48.0).sqrt();
    let z = (plus - mu - 0.5 * (plus - mu).signum() * f64::from(u8::from(plus != mu))) / sigma;
    let exact = ties == 0.0 && d.len() <= 50;
    let p = if exact {
        let max = total as usize;
        let mut counts = vec![0.0f64; max + 1];
        counts[0] = 1.0;
        for k in 1..=d.len() {
            for s in (k..=max).rev() {
                counts[s] += counts[s - k];
            }
        }
        (2.0 * counts[..=w as usize].iter().sum::<f64>() / 2f64.powi(d.len() as i32)).min(1.0)
    } else {
        norm_two_sided(z)
    };
    Ok(RankTest {
        statistic: w,
        z,
        p_value: p,
        exact,
        effect: (plus - minus) / total,
        median_difference: median(&d),
    })
}

/// Both tails of a test: chance of a result as low or lower, and as high or higher.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tails {
    pub statistic: f64,
    pub lower: f64,
    pub upper: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SignTest {
    pub above: usize,
    pub below: usize,
    pub lower: f64,
    pub upper: f64,
}

/// Sign test of a median of zero. Zeros are dropped; `None` when all are.
pub fn sign_test(d: &[f64]) -> Option<SignTest> {
    let (above, below) = (d.iter().filter(|v| **v > 0.0).count(), d.iter().filter(|v| **v < 0.0).count());
    sign_counts(above, below).map(|(lower, upper)| SignTest { above, below, lower, upper })
}

/// Chance of as few or fewer signs above, and as few or fewer below, when both
/// are equally likely; `None` without any.
pub fn sign_counts(above: usize, below: usize) -> Option<(f64, f64)> {
    let n = above + below;
    // Sum of the binomial with p = 1/2 up to k successes.
    let up_to = |k: usize| {
        let ln = |k: usize| ln_gamma(n as f64 + 1.0) - ln_gamma(k as f64 + 1.0) - ln_gamma((n - k) as f64 + 1.0) - n as f64 * std::f64::consts::LN_2;
        (0..=k).map(|k| ln(k).exp()).sum::<f64>().min(1.0)
    };
    (n > 0).then(|| (up_to(above), up_to(below)))
}

/// Removes the last digits, where a subtraction leaves noise that would undo ties.
fn snapped(v: &[f64]) -> Vec<f64> {
    let max = v.iter().fold(0.0f64, |m, x| m.max(x.abs()));
    if max == 0.0 {
        return v.to_vec();
    }
    let unit = 10f64.powi(11 - max.log10().ceil() as i32);
    v.iter().map(|x| (x * unit).round() / unit).collect()
}

/// Wilcoxon signed ranks of a median of zero, with both tails.
pub fn signed_rank(d: &[f64]) -> Result<Tails> {
    let d: Vec<f64> = snapped(d).into_iter().filter(|v| *v != 0.0).collect();
    if d.len() < 5 {
        return Err(StatError::insufficient(t!("Wilcoxon (diferencias no nulas)"), 5, d.len()));
    }
    let (r, ties) = ranks(&d.iter().map(|v| v.abs()).collect::<Vec<_>>());
    let n = d.len() as f64;
    let plus: f64 = d.iter().zip(&r).filter(|(d, _)| **d > 0.0).map(|(_, r)| r).sum();
    let total = n * (n + 1.0) / 2.0;
    if ties == 0.0 && d.len() <= 50 {
        let max = total as usize;
        let mut counts = vec![0.0f64; max + 1];
        counts[0] = 1.0;
        for k in 1..=d.len() {
            for s in (k..=max).rev() {
                counts[s] += counts[s - k];
            }
        }
        let up_to = |k: f64| (counts[..=k as usize].iter().sum::<f64>() / 2f64.powi(d.len() as i32)).min(1.0);
        return Ok(Tails { statistic: plus, lower: up_to(plus), upper: up_to(total - plus) });
    }
    let sigma = (n * (n + 1.0) * (2.0 * n + 1.0) / 24.0 - ties / 48.0).sqrt();
    let z = |c: f64| (plus - total / 2.0 + c) / sigma;
    Ok(Tails { statistic: plus, lower: norm_cdf(z(0.5)), upper: norm_cdf(-z(-0.5)) })
}

/// Mann-Whitney U of the first sample, with both tails.
pub fn mann_whitney_tails(a: &[f64], b: &[f64]) -> Result<Tails> {
    let all = snapped(&a.iter().chain(b).copied().collect::<Vec<_>>());
    let (r, ties) = ranks(&all);
    let (na, nb) = (a.len() as f64, b.len() as f64);
    let n = na + nb;
    let u = r[..a.len()].iter().sum::<f64>() - na * (na + 1.0) / 2.0;
    if ties == 0.0 && a.len() <= 30 && b.len() <= 30 {
        let counts = rank_sum_counts(a.len(), b.len());
        let total: f64 = counts.iter().sum();
        let up_to = |k: f64| (counts[..=k as usize].iter().sum::<f64>() / total).min(1.0);
        return Ok(Tails { statistic: u, lower: up_to(u), upper: up_to(na * nb - u) });
    }
    let sigma = (na * nb / 12.0 * ((n + 1.0) - ties / (n * (n - 1.0)))).sqrt();
    if sigma <= 0.0 || sigma.is_nan() {
        return Err(StatError::invalid(t!("Todos los valores son iguales: Mann-Whitney no está definido.")));
    }
    let z = |c: f64| (u - na * nb / 2.0 + c) / sigma;
    Ok(Tails { statistic: u, lower: norm_cdf(z(0.5)), upper: norm_cdf(-z(-0.5)) })
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct KruskalWallis {
    pub h: f64,
    pub df: f64,
    pub p_value: f64,
    pub epsilon_squared: f64,
    pub mean_ranks: Vec<f64>,
}

pub fn kruskal_wallis(groups: &[(String, Vec<f64>)]) -> Result<KruskalWallis> {
    if groups.len() < 2 {
        return Err(StatError::invalid(t!("Kruskal-Wallis necesita al menos dos grupos con datos.")));
    }
    let all: Vec<f64> = groups.iter().flat_map(|g| g.1.iter().copied()).collect();
    let n = all.len() as f64;
    let (r, ties) = ranks(&all);
    let correction = 1.0 - ties / (n * n * n - n);
    if correction <= 0.0 || correction.is_nan() {
        return Err(StatError::invalid(t!("Todos los valores son iguales: Kruskal-Wallis no está definido.")));
    }
    let mut start = 0;
    let mut mean_ranks = Vec::new();
    let mut sum = 0.0;
    for (_, g) in groups {
        let s: f64 = r[start..start + g.len()].iter().sum();
        sum += s * s / g.len() as f64;
        mean_ranks.push(s / g.len() as f64);
        start += g.len();
    }
    let h = (12.0 / (n * (n + 1.0)) * sum - 3.0 * (n + 1.0)) / correction;
    let df = (groups.len() - 1) as f64;
    Ok(KruskalWallis {
        h,
        df,
        p_value: chi2_sf(h, df),
        epsilon_squared: (h / (n - 1.0)).clamp(0.0, 1.0),
        mean_ranks,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Correction {
    #[default]
    Holm,
    Bonferroni,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct DunnComparison {
    pub a: String,
    pub b: String,
    pub rank_difference: f64,
    pub z: f64,
    pub p_value: f64,
    pub p_adjusted: f64,
}

/// Dunn's comparisons of every pair, or of every group with the control.
pub fn dunn(groups: &[(String, Vec<f64>)], correction: Correction, control: Option<usize>) -> Result<Vec<DunnComparison>> {
    let kw = kruskal_wallis(groups)?;
    let all: Vec<f64> = groups.iter().flat_map(|g| g.1.iter().copied()).collect();
    let n = all.len() as f64;
    let (_, ties) = ranks(&all);
    let base = n * (n + 1.0) / 12.0 - ties / (12.0 * (n - 1.0));
    let mut out = Vec::new();
    for i in 0..groups.len() {
        for j in i + 1..groups.len() {
            let (i, j) = match control {
                None => (i, j),
                Some(c) if c == i => (j, i),
                Some(c) if c == j => (i, j),
                Some(_) => continue,
            };
            let diff = kw.mean_ranks[i] - kw.mean_ranks[j];
            let se = (base * (1.0 / groups[i].1.len() as f64 + 1.0 / groups[j].1.len() as f64)).sqrt();
            let z = diff / se;
            out.push(DunnComparison {
                a: groups[i].0.clone(),
                b: groups[j].0.clone(),
                rank_difference: diff,
                z,
                p_value: norm_two_sided(z),
                p_adjusted: 0.0,
            });
        }
    }
    let raw: Vec<f64> = out.iter().map(|c| c.p_value).collect();
    let adjusted = match correction {
        Correction::Holm => holm(&raw),
        Correction::Bonferroni => bonferroni(&raw),
    };
    for (c, p) in out.iter_mut().zip(adjusted) {
        c.p_adjusted = p;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mann_whitney_exact_extreme() {
        // Complete separation of 3 vs 3: p = 2 / C(6, 3) = 0.1.
        let r = mann_whitney(&[1.0, 2.0, 3.0], &[4.0, 5.0, 6.0]).unwrap();
        assert!(r.exact && r.statistic == 0.0);
        assert!((r.p_value - 0.1).abs() < 1e-12);
        assert_eq!(r.effect, -1.0);
    }

    #[test]
    fn exact_counts_sum_to_binomial() {
        assert_eq!(rank_sum_counts(5, 7).iter().sum::<f64>(), 792.0);
        assert_eq!(rank_sum_counts(2, 2), [1.0, 1.0, 2.0, 1.0, 1.0]);
    }

    #[test]
    fn wilcoxon_exact_extreme() {
        // All five differences positive and distinct: p = 2 / 2^5.
        let r = wilcoxon(&[2.0, 4.0, 6.0, 8.0, 10.0], &[1.0, 2.0, 3.0, 4.0, 5.0]).unwrap();
        assert!((r.p_value - 0.0625).abs() < 1e-12);
        assert_eq!(r.effect, 1.0);
    }

    #[test]
    fn kruskal_hand_computed() {
        let g = vec![
            ("a".to_string(), vec![1.0, 2.0, 3.0]),
            ("b".to_string(), vec![4.0, 5.0, 6.0]),
            ("c".to_string(), vec![7.0, 8.0, 9.0]),
        ];
        let k = kruskal_wallis(&g).unwrap();
        assert!((k.h - 7.2).abs() < 1e-12);
        assert!((k.p_value - (-3.6f64).exp()).abs() < 1e-12);
        let d = dunn(&g, Correction::Bonferroni, None).unwrap();
        // z = -6 / sqrt(7.5 * 2 / 3)
        assert!((d[1].z + 6.0 / 5f64.sqrt()).abs() < 1e-12);
        assert!((d[1].p_adjusted - 3.0 * d[1].p_value).abs() < 1e-15);
    }
}
