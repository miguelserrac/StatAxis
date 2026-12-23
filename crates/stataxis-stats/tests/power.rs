//! Reference values from statsmodels, scipy and the examples in the help of
//! R's power.t.test, power.prop.test and power.anova.test.

use serde_json::{json, Value};
use stataxis_core::{Cell, Table, AnalysisResult};
use stataxis_stats::power::{nct_cdf, ncf_sf, power, precision};

fn run(v: Value) -> AnalysisResult {
    power(None, &serde_json::from_value(v).unwrap()).unwrap()
}
fn metric(r: &AnalysisResult, key: &str) -> f64 {
    r.metrics.iter().find(|m| m.key == key).unwrap_or_else(|| panic!("{key}")).value.as_f64().unwrap()
}
fn near(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() < tol, "{a} != {b}");
}

#[test]
fn noncentral_distributions() {
    for (t, df, nc, p) in [(2.0, 5.0, 1.0, 0.7780746626162148), (-1.0, 3.0, 0.5, 0.09212120981435942), (1.98, 100.0, 3.0, 0.15503691424317598), (2.1, 1.0, 2.0, 0.38671038219977316)] {
        near(nct_cdf(t, df, nc), p, 1e-8);
    }
    near(ncf_sf(3.0, 2.0, 20.0, 5.0), 0.5158682670440291, 1e-9);
    near(ncf_sf(1.5, 4.0, 100.0, 40.0), 0.9999856134064472, 1e-9);
}

#[test]
fn quantiles_with_many_degrees_of_freedom() {
    use stataxis_stats::dist::{chi2_quantile, f_critical, t_quantile};
    for (p, df, q) in [(0.975, 1e5, 1.9599877075346095), (0.9995, 1e5, 3.2906240314119137), (0.975, 1_024_000.0, 1.9599663012138688), (0.6, 4e6, 0.2533471199863082), (0.975, 16_777_214.0, 1.9599641259384648)] {
        near(t_quantile(p, df), q, 1e-10);
        near(t_quantile(1.0 - p, df), -q, 1e-10);
    }
    near(f_critical(0.05, 3.0, 1e7), 2.604910188671315, 1e-6);
    near(chi2_quantile(0.975, 1e7) / 1e7, 1.000876711955781, 1e-9);
}

#[test]
fn means() {
    let p = |test: &str, n: usize, d: f64, ratio: f64, one: bool| metric(&run(json!({"test": test, "solve": "power", "n": n, "difference": d, "ratio": ratio, "one_sided": one})), "power");
    near(p("one_mean", 20, 0.5, 1.0, false), 0.5645044184390203, 1e-6);
    near(p("one_mean", 20, 0.5, 1.0, true), 0.6951493382443411, 1e-6);
    near(p("two_means", 30, 0.5, 1.5, false), 0.5530865834946614, 1e-6);
    near(p("two_means", 20, 1.0, 1.0, false), 0.8689528, 1e-6);
    let n = |v: Value| metric(&run(v), "n");
    // 63.77, 22.02 and 892.37 with fractional sizes.
    assert_eq!(n(json!({"test": "two_means", "difference": 5.0, "sd": 10.0})), 64.0);
    assert_eq!(n(json!({"test": "two_means", "difference": 1.0, "power": 0.9})), 23.0);
    assert_eq!(n(json!({"test": "two_means", "difference": 0.2, "power": 0.95, "confidence": 0.99})), 893.0);
    // 118.69 for one sample.
    assert_eq!(metric(&run(json!({"test": "one_mean", "difference": 0.3, "power": 0.9})), "total"), 119.0);
    near(metric(&run(json!({"test": "two_means", "solve": "effect", "n": 40})), "effect"), 0.634298508579496, 1e-6);
}

#[test]
fn several_means_and_regression() {
    let r = run(json!({"test": "anova", "solve": "power", "n": 10, "means": [10, 12, 15], "sd": 4}));
    near(metric(&r, "power"), 0.6604294576174173, 1e-6);
    near(metric(&r, "size"), 0.5137011669140814, 1e-9);
    assert_eq!(metric(&run(json!({"test": "anova", "power": 0.9, "means": [10, 12, 15], "sd": 4})), "n"), 18.0);
    // Four groups, variance between 1 and within 3: 11.93.
    let m = 1.5f64.sqrt();
    let r = run(json!({"test": "anova", "means": [0, 0, m, -m], "sd": 3f64.sqrt()}));
    assert_eq!((metric(&r, "n"), metric(&r, "total")), (12.0, 48.0));
    near(metric(&run(json!({"test": "regression", "solve": "power", "n": 60, "r2": 0.2, "predictors": 4})), "power"), 0.8598404248284305, 1e-8);
    assert_eq!(metric(&run(json!({"test": "regression", "r2": 0.15 / 1.15, "predictors": 3})), "total"), 77.0);
    // The smallest detectable distance gives back the power asked for.
    let r = run(json!({"test": "anova", "solve": "effect", "n": 12, "groups": 4, "sd": 3}));
    let d = metric(&r, "effect") / 2.0;
    near(metric(&run(json!({"test": "anova", "solve": "power", "n": 12, "means": [-d, 0, 0, d], "sd": 3})), "power"), 0.8, 1e-8);
}

#[test]
fn counts_and_spreads() {
    let p = |v: Value| metric(&run(v), "power");
    near(p(json!({"test": "two_proportions", "solve": "power", "n": 150, "reference": 0.45, "expected": 0.30})), 0.7679648751377234, 1e-6);
    // power.prop.test(p1 = .50, p2 = .75, power = .90): 76.65.
    assert_eq!(metric(&run(json!({"test": "two_proportions", "reference": 0.5, "expected": 0.75, "power": 0.9})), "n"), 77.0);
    let r = run(json!({"test": "one_proportion", "solve": "power", "n": 50, "reference": 0.5, "expected": 0.7}));
    assert!(r.assumptions.iter().any(|a| a.key == "exact" && a.explanation.contains("7.8219322")), "{:?}", r.assumptions);
    near(p(json!({"test": "one_sigma", "solve": "power", "n": 25, "sigma_ratio": 1.5})), 0.8268225141544397, 1e-8);
    near(p(json!({"test": "one_sigma", "solve": "power", "n": 25, "sigma_ratio": 1.5, "one_sided": true})), 0.8813031808617291, 1e-8);
    near(p(json!({"test": "two_sigmas", "solve": "power", "n": 30, "ratio": 1.5, "sigma_ratio": 1.6})), 0.7928600971415474, 1e-6);
    // Integrating the exact density of r; the approximation may ask for one more.
    near(p(json!({"test": "correlation", "solve": "power", "n": 50, "correlation": 0.3})), 0.5721868172124174, 1e-3);
    for (r, n) in [(0.1, 782.0), (0.3, 84.0), (0.5, 29.0), (0.7, 13.0)] {
        let got = metric(&run(json!({"test": "correlation", "correlation": r})), "total");
        assert!(got == n || got == n + 1.0, "{r}: {got}");
    }
    // The effect in both directions gives back the power.
    let r = run(json!({"test": "two_rates", "solve": "effect", "n": 40, "reference": 2}));
    for key in ["effect", "effect_below"] {
        near(p(json!({"test": "two_rates", "solve": "power", "n": 40, "reference": 2, "expected": metric(&r, key)})), 0.8, 1e-8);
    }
}

#[test]
fn margins() {
    let run = |v: Value| precision(None, &serde_json::from_value(v).unwrap()).unwrap();
    // Krejcie and Morgan: 385 for any population, 278 out of 1000.
    assert_eq!(metric(&run(json!({"estimate": "proportion", "margin": 0.05})), "n"), 385.0);
    assert_eq!(metric(&run(json!({"estimate": "proportion", "margin": 0.05, "population": 1000})), "n"), 278.0);
    // t(24; 0.975) = 2.0638986: 10 · 2.0638986 / 5.
    near(metric(&run(json!({"estimate": "mean", "n": 25, "sd": 10})), "margin"), 4.1277971, 1e-6);
    let n = metric(&run(json!({"estimate": "mean", "margin": 4.1277972, "sd": 10})), "n");
    assert_eq!(n, 25.0);
}

#[test]
fn wrong_input_is_explained() {
    let fails = |v: Value| power(None, &serde_json::from_value(v).unwrap()).is_err();
    assert!(fails(json!({"difference": 0})));
    assert!(fails(json!({"test": "one_proportion", "reference": 0.5, "expected": 0.5})));
    assert!(fails(json!({"test": "one_proportion", "reference": 1.2})));
    assert!(fails(json!({"test": "anova", "means": [3]})));
    assert!(fails(json!({"test": "correlation", "correlation": 1.0})));
    assert!(fails(json!({"solve": "power", "n": 1})));
    assert!(fails(json!({"difference": 1e-9})));
    assert!(fails(json!({"column": "x"})));
    // The standard deviation can come from a column.
    let t = Table::new(vec![stataxis_core::Column::numeric("x", vec![1.0, 2.0, 3.0, 4.0, 5.0])]);
    let r = power(Some(&t), &serde_json::from_value(json!({"column": "x", "difference": 2.5f64.sqrt(), "power": 0.9})).unwrap()).unwrap();
    assert_eq!(metric(&r, "n"), 23.0);
    let sizes = r.tables.iter().find(|t| t.id == "sizes").unwrap();
    assert!(matches!(sizes.rows[2][2], Cell::Num(n) if n == 23.0));
}
