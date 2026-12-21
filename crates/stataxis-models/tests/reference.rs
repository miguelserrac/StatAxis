//! Reference values computed independently with statsmodels 0.14,
//! scikit-learn, SciPy and arch on the same pseudo-random series.

use stataxis_core::{Column, RunContext, Table};
use stataxis_models::arima::{self, Order};
use stataxis_models::cluster::{self, Linkage};
use stataxis_models::formula::Formula;
use stataxis_models::{garch, linear, logistic, tsa};

fn close(got: f64, want: f64, rel: f64) {
    assert!((got - want).abs() <= rel * want.abs().max(1e-12), "obtained {got}, expected {want}");
}

/// Portable generator, so that other tools can rebuild the same data.
fn lcg(n: usize, mut s: u64) -> Vec<f64> {
    (0..n)
        .map(|_| {
            s = (s * 1_103_515_245 + 12_345) % 2_147_483_648;
            s as f64 / 2_147_483_648.0
        })
        .collect()
}

fn shocks(n: usize, seed: u64) -> Vec<f64> {
    lcg(3 * n, seed).chunks(3).map(|c| (c[0] + c[1] + c[2] - 1.5) * 2.0).collect()
}

fn table() -> Table {
    let u = lcg(400, 99);
    let row = |i: usize| &u[5 * i..5 * i + 5];
    let a: Vec<f64> = (0..80).map(|i| row(i)[0] * 10.0).collect();
    let b: Vec<f64> = (0..80).map(|i| row(i)[1] * 4.0 + 0.3 * a[i]).collect();
    let e: Vec<f64> = (0..80).map(|i| (row(i)[2] + row(i)[3] - 1.0) * 3.0).collect();
    let y = (0..80).map(|i| 2.0 + 1.5 * a[i] - 0.8 * b[i] + e[i]).collect();
    let yb = (0..80).map(|i| f64::from(u8::from(a[i] - b[i] + e[i] > 2.5))).collect();
    let w = (0..80).map(|i| 1.0 + row(i)[4]).collect();
    Table::new(vec![
        Column::numeric("a", a),
        Column::numeric("b", b),
        Column::numeric("y", y),
        Column::numeric("yb", yb),
        Column::numeric("w", w),
    ])
}

#[test]
fn ordinary_least_squares() {
    let t = table();
    let d = Formula::parse("y ~ a + b").unwrap().design(&t).unwrap();
    let f = linear::fit(&d, None, false, 0.05).unwrap();
    for (c, (b, se)) in f.coefficients.iter().zip([(1.665300973707, 0.372965708566), (1.520675547571, 0.056335675719), (-0.751657512766, 0.122604125797)]) {
        close(c.estimate, b, 1e-9);
        close(c.std_error, se, 1e-9);
    }
    close(f.r_squared, 0.9204638893531628, 1e-10);
    close(f.adj_r_squared, 0.9183980163493488, 1e-10);
    close(f.f_statistic, 445.55686029771937, 1e-9);
    close(f.log_likelihood, -128.96410671572366, 1e-10);
    // statsmodels does not count the variance as a parameter.
    let shift = f.aic - 263.9282134314473;
    assert!(shift.abs() < 1e-8 || (shift - 2.0).abs() < 1e-8);
    close(f.durbin_watson, 2.294538778796157, 1e-10);
    close(f.breusch_pagan, 0.8217047581914194, 1e-9);
    close(f.breusch_pagan_p, 0.6630848095553412, 1e-9);
    close(f.coefficients[1].vif.unwrap(), 1.573209438465913, 1e-9);
    close(f.cooks_distance[0], 0.018958596156, 1e-9);
    close(f.studentized[0], 1.126470094291, 1e-9);
    close(f.leverage[1], 0.014893682621, 1e-9);
    close(f.fitted[0], 12.385536510472, 1e-10);
    close(f.mean_ci.0[0], 11.875598760127, 1e-9);
    close(f.prediction_ci.1[0], 14.899826127963, 1e-9);

    let robust = linear::fit(&d, None, true, 0.05).unwrap();
    for (c, se) in robust.coefficients.iter().zip([0.376968497826, 0.053562077977, 0.115450414227]) {
        close(c.std_error, se, 1e-9);
    }
    // The global test and the interval of the mean use the same covariance.
    close(robust.f_statistic, 467.5910037153027, 1e-9);
    close(robust.f_p_value, 8.4612848941850e-44, 1e-7);
    close(robust.mean_ci.0[0], 11.865171231589, 1e-9);
    close(robust.mean_ci.1[0], 12.905901789354, 1e-9);
    let weighted = linear::fit(&d, Some(t.numeric("w").unwrap()), false, 0.05).unwrap();
    for (c, (b, se)) in weighted.coefficients.iter().zip([(1.55958682203, 0.377178668041), (1.530744717649, 0.058033745598), (-0.750675548834, 0.125421167845)]) {
        close(c.estimate, b, 1e-9);
        close(c.std_error, se, 1e-9);
    }
    close(weighted.r_squared, 0.9177208215301437, 1e-9);
}

#[test]
fn logistic_regression() {
    let d = Formula::parse("yb ~ a + b").unwrap().design(&table()).unwrap();
    let f = logistic::fit(&d, 0.0, 0.05).unwrap();
    for (c, (b, se)) in f.coefficients.iter().zip([(-5.714853357229, 1.97857308295), (1.775940335608, 0.456734720155), (-1.637317543427, 0.557012672189)]) {
        close(c.estimate, b, 1e-6);
        close(c.std_error, se, 1e-6);
    }
    close(f.log_likelihood, -17.325577961465363, 1e-9);
    close(f.null_log_likelihood, -51.14906397628512, 1e-9);
    close(f.auc, 0.9685534591194969, 1e-12);
}

#[test]
fn clustering() {
    let t = table();
    let (a, b) = (t.numeric("a").unwrap(), t.numeric("b").unwrap());
    let x: Vec<Vec<f64>> = a.iter().zip(b).map(|(a, b)| vec![*a, *b]).collect();
    let ctx = RunContext::default();
    let k = cluster::kmeans(&x, 3, 20, &ctx).unwrap();
    close(k.inertia, 162.99644431274902, 1e-9);
    let labels: Vec<Option<usize>> = k.labels.iter().map(|l| Some(*l)).collect();
    close(cluster::silhouette(&x, &labels).unwrap().0, 0.4871854648213748, 1e-9);
    for (l, heights) in [
        (Linkage::Ward, [8.474502358263, 14.703512358742, 35.711130600621]),
        (Linkage::Complete, [5.629586952637, 6.205691246114, 10.899720339964]),
        (Linkage::Average, [2.615074532379, 3.554951386817, 5.882417063994]),
    ] {
        let m = cluster::hierarchical(&x, l, &ctx).unwrap();
        for (got, want) in m[76..].iter().zip(heights) {
            close(got.height, want, 1e-9);
        }
    }
    let db = cluster::dbscan(&x, 0.8, 4, &ctx).unwrap();
    assert_eq!(db.iter().flatten().max(), Some(&4));
    assert_eq!(db.iter().filter(|l| l.is_none()).count(), 16);
}

fn arma_series() -> Vec<f64> {
    let e = shocks(200, 12_345);
    let mut y = vec![e[0]];
    for t in 1..200 {
        y.push(e[t] + 0.6 * y[t - 1] + 0.3 * e[t - 1]);
    }
    y
}

#[test]
fn unit_root_tests() {
    let y = arma_series();
    let w: Vec<f64> = y.iter().scan(0.0, |a, v| { *a += v; Some(*a) }).collect();
    for (s, trend, lags, stat, p, crit5, kpss, kpss_lags) in [
        (&y, false, 3, -6.634861435089282, 5.5956862141289035e-09, -2.876401960790147, 0.057948533636943855, 7),
        (&y, true, 3, -6.6347849087604365, 9.30271741904823e-08, -3.4331312406289043, 0.048633194796948255, 7),
        (&w, false, 4, -1.1647470118939427, 0.6885739252163766, -2.876478799035722, 1.41572097028314, 9),
        (&w, true, 2, -2.9345832192855115, 0.15129742004082397, -3.4330150618380553, 0.22470365031270806, 9),
    ] {
        let a = tsa::adf(s, trend).unwrap();
        assert_eq!(a.lags, lags);
        close(a.statistic, stat, 1e-7);
        close(a.p_value, p, 1e-5);
        close(a.critical[1], crit5, 1e-6);
        let k = tsa::kpss(s, trend).unwrap();
        assert_eq!(k.lags, kpss_lags);
        close(k.statistic, kpss, 1e-8);
    }
    let lb = tsa::ljung_box(&y, 10, 0);
    close(lb.statistic, 192.735754, 1e-7);
}

#[test]
fn arma_maximum_likelihood() {
    let y = arma_series();
    let f = arima::fit(&y, &[], &[], Order { p: 1, q: 1, ..Order::default() }, false, &RunContext::default()).unwrap();
    let get = |n: &str| f.parameters.iter().find(|p| p.name == n).unwrap();
    close(f.log_likelihood, -276.2346745313892, 1e-7);
    close(get("ar1").estimate, 0.62422179, 1e-3);
    close(get("ma1").estimate, 0.22705301, 3e-3);
    close(get("media").estimate, -0.12608269, 3e-3);
    close(f.sigma2, 0.92348619, 1e-3);
    // Observed information here, outer product of gradients in the reference.
    close(get("ar1").std_error, 0.0789, 0.25);
    let p = f.forecast(3, &[]).unwrap();
    for (got, want) in p.mean.iter().zip([-0.59598758, -0.41940756, -0.30918246]) {
        close(*got, want, 2e-3);
    }
    for (got, want) in p.std.iter().zip([0.96098189, 1.26202528, 1.36142275]) {
        close(*got, want, 1e-3);
    }
}

#[test]
fn garch_quasi_maximum_likelihood() {
    let mut h: f64 = 1.0;
    let r: Vec<f64> = shocks(2_000, 777)
        .into_iter()
        .map(|z| {
            let x = h.sqrt() * z;
            h = 0.1 + 0.1 * x * x + 0.8 * h;
            x + 0.05
        })
        .collect();
    let g = garch::fit(&r).unwrap();
    assert!(g.log_likelihood >= -2739.235735996793 - 1e-3, "{}", g.log_likelihood);
    for (p, (v, se)) in g.parameters.iter().zip([(0.037933, 0.020903), (0.082389, 0.037661), (0.055061, 0.015459), (0.855180, 0.051394)]) {
        close(p.estimate, v, 5e-3);
        close(p.std_error, se, 0.03);
    }
    for (got, want) in g.forecast(3).iter().zip([0.79468316, 0.80574306, 0.81581023]) {
        close(*got, want, 3e-3);
    }
}
