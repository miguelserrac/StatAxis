//! Parametric comparison of means and homogeneity of variances.

use stataxis_core::{t, tf};
use crate::descriptive::{mean, median, variance};
use crate::dist::{f_sf, t_quantile, t_two_sided};
use crate::dunnett::Dunnett;
use crate::studentized::{studentized_range_critical, studentized_range_sf};
use stataxis_core::{Result, StatError};

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct TTest {
    pub t: f64,
    pub df: f64,
    pub p_value: f64,
    pub difference: f64,
    pub ci_low: f64,
    pub ci_high: f64,
    pub cohens_d: f64,
    pub hedges_g: f64,
}

fn need(context: &str, group: &[f64]) -> Result<()> {
    if group.len() < 2 {
        return Err(StatError::insufficient(context, 2, group.len()));
    }
    Ok(())
}

fn t_result(diff: f64, se: f64, df: f64, d: f64, alpha: f64) -> Result<TTest> {
    if se <= 0.0 || !se.is_finite() {
        return Err(StatError::invalid(t!("Los datos no tienen variabilidad: el estadístico t no está definido.")));
    }
    let t = diff / se;
    let crit = t_quantile(1.0 - alpha / 2.0, df);
    Ok(TTest {
        t,
        df,
        p_value: t_two_sided(t, df),
        difference: diff,
        ci_low: diff - crit * se,
        ci_high: diff + crit * se,
        cohens_d: d,
        hedges_g: d * (1.0 - 3.0 / (4.0 * df - 1.0)),
    })
}

/// Two-sample t test; Welch's version when `welch` is true.
pub fn t_test(a: &[f64], b: &[f64], welch: bool, alpha: f64) -> Result<TTest> {
    need(t!("el test t"), a)?;
    need(t!("el test t"), b)?;
    let (na, nb) = (a.len() as f64, b.len() as f64);
    let (va, vb) = (variance(a), variance(b));
    let diff = mean(a) - mean(b);
    let pooled = ((na - 1.0) * va + (nb - 1.0) * vb) / (na + nb - 2.0);
    let d = diff / pooled.sqrt();
    if welch {
        let (sa, sb) = (va / na, vb / nb);
        let df = (sa + sb).powi(2) / (sa * sa / (na - 1.0) + sb * sb / (nb - 1.0));
        let mut r = t_result(diff, (sa + sb).sqrt(), df, d, alpha)?;
        r.hedges_g = d * (1.0 - 3.0 / (4.0 * (na + nb - 2.0) - 1.0));
        Ok(r)
    } else {
        t_result(diff, (pooled * (1.0 / na + 1.0 / nb)).sqrt(), na + nb - 2.0, d, alpha)
    }
}

pub fn paired_t_test(a: &[f64], b: &[f64], alpha: f64) -> Result<TTest> {
    let d: Vec<f64> = a.iter().zip(b).map(|(x, y)| x - y).collect();
    need(t!("el test t pareado"), &d)?;
    let (m, s) = (mean(&d), variance(&d).sqrt());
    let n = d.len() as f64;
    t_result(m, s / n.sqrt(), n - 1.0, m / s, alpha)
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Anova {
    pub f: f64,
    pub df_between: f64,
    pub df_within: f64,
    pub p_value: f64,
    pub ss_between: f64,
    pub ss_within: f64,
    pub ms_within: f64,
    pub eta_squared: f64,
    pub omega_squared: f64,
}

fn check_groups(context: &str, groups: &[(String, Vec<f64>)]) -> Result<()> {
    if groups.len() < 2 {
        return Err(StatError::invalid(tf!("{} necesita al menos dos grupos con datos.", context)));
    }
    for (name, g) in groups {
        if g.len() < 2 {
            return Err(StatError::insufficient(tf!("{} en el grupo «{}»", context, name), 2, g.len()));
        }
    }
    Ok(())
}

pub fn anova(groups: &[(String, Vec<f64>)]) -> Result<Anova> {
    check_groups("ANOVA", groups)?;
    let n: usize = groups.iter().map(|g| g.1.len()).sum();
    let grand = groups.iter().flat_map(|g| &g.1).sum::<f64>() / n as f64;
    let (mut ssb, mut ssw) = (0.0, 0.0);
    for (_, g) in groups {
        let m = mean(g);
        ssb += g.len() as f64 * (m - grand).powi(2);
        ssw += g.iter().map(|v| (v - m).powi(2)).sum::<f64>();
    }
    let (dfb, dfw) = ((groups.len() - 1) as f64, (n - groups.len()) as f64);
    let msw = ssw / dfw;
    if msw <= 0.0 {
        return Err(StatError::invalid(t!("No hay variabilidad dentro de los grupos: ANOVA no está definido.")));
    }
    let f = ssb / dfb / msw;
    Ok(Anova {
        f,
        df_between: dfb,
        df_within: dfw,
        p_value: f_sf(f, dfb, dfw),
        ss_between: ssb,
        ss_within: ssw,
        ms_within: msw,
        eta_squared: ssb / (ssb + ssw),
        omega_squared: ((ssb - dfb * msw) / (ssb + ssw + msw)).max(0.0),
    })
}

/// Welch's heteroscedastic one-way ANOVA: `(F, df1, df2, p)`.
pub fn welch_anova(groups: &[(String, Vec<f64>)]) -> Result<(f64, f64, f64, f64)> {
    check_groups(t!("ANOVA de Welch"), groups)?;
    let k = groups.len() as f64;
    let w: Vec<f64> = groups.iter().map(|g| g.1.len() as f64 / variance(&g.1)).collect();
    if w.iter().any(|v| !v.is_finite()) {
        return Err(StatError::invalid(t!("Algún grupo no tiene variabilidad: ANOVA de Welch no está definido.")));
    }
    let sw: f64 = w.iter().sum();
    let means: Vec<f64> = groups.iter().map(|g| mean(&g.1)).collect();
    let grand = w.iter().zip(&means).map(|(w, m)| w * m).sum::<f64>() / sw;
    let a = w.iter().zip(&means).map(|(w, m)| w * (m - grand).powi(2)).sum::<f64>() / (k - 1.0);
    let lambda: f64 = w
        .iter()
        .zip(groups)
        .map(|(w, g)| (1.0 - w / sw).powi(2) / (g.1.len() as f64 - 1.0))
        .sum();
    let f = a / (1.0 + 2.0 * (k - 2.0) / (k * k - 1.0) * lambda);
    let df2 = (k * k - 1.0) / (3.0 * lambda);
    Ok((f, k - 1.0, df2, f_sf(f, k - 1.0, df2)))
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Comparison {
    pub a: String,
    pub b: String,
    pub difference: f64,
    pub ci_low: f64,
    pub ci_high: f64,
    pub statistic: f64,
    pub p_adjusted: f64,
}

/// All pairwise comparisons: Tukey HSD, or Games-Howell when `welch` is true.
pub fn tukey_hsd(groups: &[(String, Vec<f64>)], welch: bool, alpha: f64) -> Result<Vec<Comparison>> {
    let an = anova(groups)?;
    let k = groups.len();
    let common = (!welch).then(|| studentized_range_critical(alpha, k, an.df_within));
    let mut out = Vec::new();
    for i in 0..k {
        for j in i + 1..k {
            let (a, b) = (&groups[i].1, &groups[j].1);
            let (na, nb) = (a.len() as f64, b.len() as f64);
            let diff = mean(a) - mean(b);
            let (se, df) = if welch {
                let (sa, sb) = (variance(a) / na, variance(b) / nb);
                (
                    ((sa + sb) / 2.0).sqrt(),
                    (sa + sb).powi(2) / (sa * sa / (na - 1.0) + sb * sb / (nb - 1.0)),
                )
            } else {
                ((an.ms_within / 2.0 * (1.0 / na + 1.0 / nb)).sqrt(), an.df_within)
            };
            let q = diff.abs() / se;
            let crit = common.unwrap_or_else(|| studentized_range_critical(alpha, k, df));
            out.push(Comparison {
                a: groups[i].0.clone(),
                b: groups[j].0.clone(),
                difference: diff,
                ci_low: diff - crit * se,
                ci_high: diff + crit * se,
                statistic: q,
                p_adjusted: studentized_range_sf(q, k, df),
            });
        }
    }
    Ok(out)
}

/// Every group against one: Dunnett, or Welch's contrasts with Bonferroni's
/// correction when the variances differ.
pub fn against_control(groups: &[(String, Vec<f64>)], control: usize, welch: bool, alpha: f64) -> Result<Vec<Comparison>> {
    let an = anova(groups)?;
    let c = &groups[control].1;
    let (nc, k) = (c.len() as f64, groups.len() as f64 - 1.0);
    let others: Vec<&(String, Vec<f64>)> = groups.iter().enumerate().filter(|(i, _)| *i != control).map(|(_, g)| g).collect();
    let dunnett = Dunnett::groups(c.len(), &others.iter().map(|g| g.1.len()).collect::<Vec<_>>(), an.df_within);
    let common = if welch { 0.0 } else { dunnett.critical(alpha) };
    Ok(others
        .iter()
        .map(|(name, g)| {
            let n = g.len() as f64;
            let difference = mean(g) - mean(c);
            let (sa, sb) = (variance(g) / n, variance(c) / nc);
            let se = if welch { (sa + sb).sqrt() } else { (an.ms_within * (1.0 / n + 1.0 / nc)).sqrt() };
            let t = difference / se;
            let (crit, p) = if welch {
                let df = (sa + sb).powi(2) / (sa * sa / (n - 1.0) + sb * sb / (nc - 1.0));
                (t_quantile(1.0 - alpha / (2.0 * k), df), (k * t_two_sided(t, df)).min(1.0))
            } else {
                (common, dunnett.sf(t.abs()))
            };
            Comparison { a: name.clone(), b: groups[control].0.clone(), difference, ci_low: difference - crit * se, ci_high: difference + crit * se, statistic: t, p_adjusted: p }
        })
        .collect())
}

/// Levene's test. With `center_median` it is the Brown-Forsythe variant.
pub fn levene(groups: &[(String, Vec<f64>)], center_median: bool) -> Result<(f64, f64)> {
    check_groups("Levene", groups)?;
    let z: Vec<(String, Vec<f64>)> = groups
        .iter()
        .map(|(name, g)| {
            let c = if center_median { median(g) } else { mean(g) };
            (name.clone(), g.iter().map(|v| (v - c).abs()).collect())
        })
        .collect();
    let a = anova(&z)?;
    Ok((a.f, a.p_value))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groups() -> Vec<(String, Vec<f64>)> {
        vec![
            ("a".into(), vec![6.0, 8.0, 4.0, 5.0, 3.0, 4.0]),
            ("b".into(), vec![8.0, 12.0, 9.0, 11.0, 6.0, 8.0]),
            ("c".into(), vec![13.0, 9.0, 11.0, 8.0, 7.0, 12.0]),
        ]
    }

    #[test]
    fn anova_textbook_example() {
        // SSB = 84, SSW = 68, F(2, 15) = 9.264705...
        let a = anova(&groups()).unwrap();
        assert!((a.ss_between - 84.0).abs() < 1e-10 && (a.ss_within - 68.0).abs() < 1e-10);
        assert!((a.f - 9.264705882352942).abs() < 1e-10);
        assert!((a.p_value - 0.0023987773293929).abs() < 1e-8);
        assert!((a.eta_squared - 84.0 / 152.0).abs() < 1e-12);
    }

    #[test]
    fn t_squared_equals_f_for_two_groups() {
        let g = &groups()[..2];
        let t = t_test(&g[0].1, &g[1].1, false, 0.05).unwrap();
        let a = anova(g).unwrap();
        assert!((t.t * t.t - a.f).abs() < 1e-10 && (t.p_value - a.p_value).abs() < 1e-10);
        // Welch's ANOVA with two groups equals Welch's t test.
        let w = t_test(&g[0].1, &g[1].1, true, 0.05).unwrap();
        let wa = welch_anova(g).unwrap();
        assert!((w.t * w.t - wa.0).abs() < 1e-9 && (w.df - wa.2).abs() < 1e-9);
    }

    #[test]
    fn paired_reference() {
        let r = paired_t_test(&[5.0, 7.0, 9.0, 6.0], &[4.0, 5.0, 8.0, 6.0], 0.05).unwrap();
        // Differences 1, 2, 1, 0: mean 1, sd sqrt(2/3).
        assert!((r.t - 1.0 / ((2.0f64 / 3.0).sqrt() / 2.0)).abs() < 1e-12);
        assert_eq!(r.df, 3.0);
    }

    #[test]
    fn tukey_interval_agrees_with_p_value() {
        for welch in [false, true] {
            for c in tukey_hsd(&groups(), welch, 0.05).unwrap() {
                assert_eq!(c.p_adjusted < 0.05, c.ci_low > 0.0 || c.ci_high < 0.0);
            }
        }
    }

    #[test]
    fn constant_groups_are_rejected() {
        assert!(t_test(&[1.0, 1.0], &[1.0, 1.0], false, 0.05).is_err());
        assert!(anova(&[("a".into(), vec![1.0, 1.0]), ("b".into(), vec![2.0, 2.0])]).is_err());
    }
}
