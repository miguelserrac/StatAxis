//! Specification tests, cointegration and vector autoregressions against
//! statsmodels, on the logarithms of the GDP, consumption and investment of
//! the United States (1959-2009).

use stataxis_models::econometrics::{breaks, breusch_godfrey, chow, cusum, independent, reset, residuals, white, Test};
use stataxis_models::tsa::engle_granger;
use stataxis_models::vector::{johansen, Var};

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol * b.abs().max(1e-3), "{a} != {b}");
}

/// GDP, consumption, investment and interest rate.
fn macro_data() -> Vec<Vec<f64>> {
    let rows: Vec<Vec<f64>> = include_str!("macro.csv").lines().skip(1).map(|l| l.split(',').map(|v| v.parse().unwrap()).collect()).collect();
    (2..6).map(|j| rows.iter().map(|r| r[j]).collect()).collect()
}

fn growth() -> Vec<Vec<f64>> {
    macro_data()[..3].iter().map(|s| s.windows(2).map(|w| w[1] - w[0]).collect()).collect()
}

fn same(t: Test, statistic: f64, p: f64) {
    close(t.statistic, statistic, 1e-6);
    close(t.p_value, p, 1e-5);
}

#[test]
fn tests_of_a_regression() {
    let d = macro_data();
    let y = &d[1];
    let n = y.len();
    let x = vec![vec![1.0; n], d[0].clone(), d[3].clone()];
    let e = residuals(&x, y).unwrap();
    close(e.iter().map(|v| v * v).sum(), 0.037_860_724_568, 1e-8);
    same(white(&x, &e).unwrap(), 14.150_380_134, 0.014_681_877);
    assert_eq!(white(&x, &e).unwrap().df, 5.0);
    close(breusch_godfrey(&x, &e, 1).unwrap().statistic, 149.820_432_078, 1e-7);
    close(breusch_godfrey(&x, &e, 4).unwrap().statistic, 151.777_113_915, 1e-7);
    same(reset(&x, y).unwrap(), 1.857_732_853, 0.158_735_222);
    let at = |b: usize| (0..n).map(|i| i >= b).collect::<Vec<_>>();
    same(chow(&x, y, &at(100)).unwrap(), 6.295_560_873, 0.000_423_317);
    close(chow(&x, y, &at(50)).unwrap().statistic, 22.635_007_515, 1e-7);
    let all = breaks(&x, y);
    let top = all.iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
    assert_eq!((top.0, all[0].0, all.len()), (43, 31, 142));
    close(top.1, 41.421_256_402, 1e-7);
    let (path, s, p) = cusum(&e, 3);
    close(s, 1.749_233_133, 1e-7);
    close(p, 0.004_398_525, 1e-6);
    assert!(path.last().unwrap().abs() < 1e-8);
    // A dummy equals its square, and a repeated column adds nothing.
    let half: Vec<f64> = (0..n).map(|i| f64::from(u8::from(i > 90))).collect();
    let cols = vec![vec![1.0; n], half.clone(), half.iter().map(|v| 2.0 * v + 1.0).collect(), d[0].clone()];
    assert_eq!(independent(cols).len(), 3);
}

#[test]
fn cointegration() {
    let d = macro_data();
    let n = d[0].len();
    let e = residuals(&vec![vec![1.0; n], d[0].clone()], &d[1]).unwrap();
    let r = engle_granger(&e, 2).unwrap();
    close(r.statistic, -3.535_113_766, 1e-6);
    close(r.p_value, 0.029_407_01, 1e-5);
    [-3.951_478_986, -3.366_545_234, -3.065_512_7].iter().zip(r.critical).for_each(|(w, c)| close(c, *w, 1e-8));
    let j = johansen(&d[..3], 1).unwrap();
    [28.868_230_656, 11.443_631_119, 2.590_840_49].iter().zip(&j.trace).for_each(|(w, v)| close(*v, *w, 1e-5));
    [17.424_599_538, 8.852_790_628, 2.590_840_49].iter().zip(&j.largest).for_each(|(w, v)| close(*v, *w, 1e-5));
    [0.083_038_278, 0.043_087_894, 0.012_807_037].iter().zip(&j.eigenvalues).for_each(|(w, v)| close(*v, *w, 1e-5));
    close(j.vectors[(1, 0)], -14.414_741_116 / 0.717_256_31, 1e-4);
    close(j.vectors[(2, 0)], 11.232_874_313 / 0.717_256_31, 1e-4);
    close(johansen(&d[..3], 2).unwrap().trace[0], 30.641_065_995, 1e-5);
    assert!(johansen(&d[..1], 1).is_err() && engle_granger(&e, 7).is_err());
}

#[test]
fn vector_autoregression() {
    let g = growth();
    let m = Var::fit(&g, 2, 0).unwrap();
    close(m.log_likelihood, 1_962.570_833_188, 1e-8);
    close(m.aic, -27.929_339_531, 1e-8);
    close(m.bic, -27.583_016_208, 1e-8);
    close(m.hqic, -27.789_187_78, 1e-8);
    [0.001_527, -0.279_435, 0.675_016, 0.033_219, 0.008_221, 0.290_458, -0.007_321].iter().enumerate().for_each(|(i, w)| close(m.coefficients[(i, 0)], *w, 1e-3));
    [0.005_863, 0.888_892, 0.687_825, 0.137_234].iter().enumerate().for_each(|(i, w)| close(m.std_errors[(i, 2)], *w, 1e-3));
    close(m.largest_root(), 0.614_449_988, 1e-7);
    let (mean, se) = m.forecast(3);
    close(mean[0][0], 0.005_025_868, 1e-6);
    close(mean[2][2], 0.003_933_079, 1e-6);
    // 95 % interval: half width over the normal quantile.
    close(se[0][0], (0.019_838_016_2 - 0.005_025_868) / 1.959_963_985, 1e-6);
    close(se[1][2], (0.021_295_719_6 - 0.007_643_490_1) / 1.959_963_985, 1e-6);
    let r = m.impulse(4).unwrap();
    close(r[0][(1, 0)], 0.003_948_403_7, 1e-6);
    close(r[1][(2, 1)], 0.019_445_508_3, 1e-6);
    close(r[2][(2, 2)], -0.000_520_582_3, 1e-5);
    let se = m.impulse_errors(2).unwrap();
    for (h, i, j, w) in [(0, 0, 0, 0.000_377_867_9), (0, 2, 1, 0.001_669_134_3), (1, 0, 1, 0.000_561_130_1), (1, 2, 0, 0.003_141_864_2), (2, 1, 2, 0.000_467_302_3), (2, 2, 1, 0.003_236_882_5)] {
        close(se[h][(i, j)], w, 1e-3);
    }
    let v = &m.variance_shares(5).unwrap()[4];
    close(v[(0, 1)], 0.185_048_805_6, 1e-7);
    close(v[(2, 2)], 0.208_430_265, 1e-7);
    let (f, d1, d2, p) = m.causality(1, 0).unwrap();
    close(f, 16.971_933_172, 1e-7);
    assert_eq!((d1, d2), (2.0, 3.0 * 193.0));
    close(p / 6.873_066_484e-8, 1.0, 1e-4);
    let (q, df, _) = m.whiteness(8).unwrap();
    close(q, 73.402_180_63, 1e-7);
    assert_eq!(df, 54.0);
    // Order chosen on the same rows for every candidate.
    let bic = |p: usize| Var::fit(&g, p, 8).unwrap().bic;
    close(bic(1), -27.82, 1e-3);
    close(bic(4), -27.35, 1e-3);
}
