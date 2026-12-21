//! Values computed independently with SciPy 1.x and statsmodels.

use stataxis_stats::{
    contingency::{chi_square, fisher_exact},
    correlation::{correlate, CorrelationMethod},
    descriptive, means, nonparametric, normality,
    studentized::studentized_range_sf,
};

const A: [f64; 7] = [6.1, 8.2, 4.3, 5.5, 3.7, 4.9, 5.2];
const B: [f64; 6] = [8.4, 12.1, 9.3, 11.2, 6.6, 8.8];
const C: [f64; 8] = [13.5, 9.9, 11.7, 8.1, 7.3, 12.6, 10.2, 14.4];
const Y: [f64; 13] = [1.2, 3.4, 2.2, 0.7, 0.1, 1.9, 1.1, 5.5, 2.8, 4.1, 0.3, 2.0, 3.9];

fn groups() -> Vec<(String, Vec<f64>)> {
    vec![("a".into(), A.to_vec()), ("b".into(), B.to_vec()), ("c".into(), C.to_vec())]
}

#[track_caller]
fn close(actual: f64, expected: f64, tol: f64) {
    assert!((actual - expected).abs() <= tol * (1.0 + expected.abs()), "{actual} != {expected}");
}

#[test]
fn t_tests() {
    let w = means::t_test(&A, &B, true, 0.05).unwrap();
    close(w.t, -4.0656560553976595, 1e-12);
    close(w.df, 9.064124509112455, 1e-12);
    close(w.p_value, 0.0027766194347378834, 1e-9);
    let s = means::t_test(&A, &B, false, 0.05).unwrap();
    close(s.t, -4.169883143751155, 1e-12);
    close(s.p_value, 0.001563026636161628, 1e-9);
}

#[test]
fn anova_family() {
    let a = means::anova(&groups()).unwrap();
    close(a.f, 13.912144063859925, 1e-12);
    close(a.p_value, 0.00022263375072004252, 1e-9);
    let w = means::welch_anova(&groups()).unwrap();
    close(w.0, 16.430210478376825, 1e-12);
    close(w.2, 11.244008320782143, 1e-12);
    close(w.3, 0.00046025373052207847, 1e-9);
    let (bf, p) = means::levene(&groups(), true).unwrap();
    close(bf, 1.7354589759330492, 1e-10);
    close(p, 0.20454884655329558, 1e-9);
    close(means::levene(&groups(), false).unwrap().0, 1.7922972786212839, 1e-10);
}

#[test]
fn tukey() {
    let t = means::tukey_hsd(&groups(), false, 0.05).unwrap();
    close(t[0].p_adjusted, 7.52057838e-03, 1e-7);
    close(t[1].p_adjusted, 1.79990701e-04, 1e-7);
    close(t[2].p_adjusted, 3.63586546e-01, 1e-7);
    close(t[0].ci_low, -6.92754143, 1e-6);
    close(t[2].ci_low, -4.41820617, 1e-6);
    close(studentized_range_sf(3.0, 3, 5.0), 0.17989226, 1e-7);
    close(studentized_range_sf(4.5, 3, 5.0), 0.05401966, 1e-7);
    close(studentized_range_sf(3.5, 5, 30.0), 0.12354835184177804, 1e-8);
}

#[test]
fn rank_tests() {
    let k = nonparametric::kruskal_wallis(&groups()).unwrap();
    close(k.h, 12.352659245516392, 1e-12);
    close(k.p_value, 0.002078041069056302, 1e-10);
    let u = nonparametric::mann_whitney(&A, &B).unwrap();
    assert!(u.exact && u.statistic == 1.0);
    close(u.p_value, 0.002331002331002331, 1e-12);
    let x: Vec<f64> = A.iter().chain(&B).copied().collect();
    let y: Vec<f64> = Y.iter().map(|v| v * 2.5).collect();
    let w = nonparametric::wilcoxon(&x[..12], &y[..12]).unwrap();
    assert_eq!(w.statistic, 20.0);
    close(w.p_value, 0.1513671875, 1e-12);
}

#[test]
fn correlations() {
    let x: Vec<f64> = A.iter().chain(&B).copied().collect();
    let (r, p) = correlate(&x, &Y, CorrelationMethod::Pearson).unwrap();
    close(r, 0.41063617118193463, 1e-12);
    close(p, 0.16338169605661615, 1e-9);
    let (r, p) = correlate(&x, &Y, CorrelationMethod::Spearman).unwrap();
    close(r, 0.4835164835164835, 1e-12);
    close(p, 0.09413469259693935, 1e-9);
    // Rounding (half to even, as NumPy) creates ties on both variables.
    let rx: Vec<f64> = x.iter().map(|v| v.round_ties_even()).collect();
    let ry: Vec<f64> = Y.iter().map(|v| v.round_ties_even()).collect();
    let (r, p) = correlate(&rx, &ry, CorrelationMethod::Kendall).unwrap();
    close(r, 0.3663425571349248, 1e-12);
    close(p, 0.10274831259109664, 1e-10);
}

#[test]
fn normality_tests() {
    let v: Vec<f64> = A.iter().chain(&B).chain(&C).copied().collect();
    let s = normality::shapiro_wilk(&v).unwrap();
    close(s.statistic, 0.969087151436074, 1e-6);
    close(s.p_value, 0.7127468749935786, 1e-4);
    let s = normality::shapiro_wilk(&A).unwrap();
    close(s.statistic, 0.9264973431648035, 1e-6);
    close(s.p_value, 0.5215195996032465, 1e-4);
    close(normality::jarque_bera(&v).unwrap().p_value, 0.6015371607952649, 1e-10);
    let d = normality::dagostino_pearson(&v).unwrap();
    close(d.statistic, 1.7061355570503847, 1e-9);
    close(d.p_value, 0.4261057268016386, 1e-9);
    let (skew, kurt) = descriptive::shape(&v);
    close(skew, 0.1637141917166749, 1e-10);
    close(kurt, -0.9796939348029974, 1e-10);
}

#[test]
fn contingency_tests() {
    let c = chi_square(&[vec![12.0, 5.0, 9.0], vec![7.0, 14.0, 10.0]]).unwrap();
    close(c.statistic, 5.233250620347395, 1e-12);
    close(c.p_value, 0.0730489649335201, 1e-10);
    let f = fisher_exact(&[vec![8.0, 2.0], vec![1.0, 5.0]]).unwrap();
    close(f.p_value, 0.034965034965034975, 1e-10);
    close(f.odds_ratio, 20.0, 1e-12);
}
