//! Reliability against lifelines, scipy and statsmodels, with the ball bearing
//! lives of Lieblein and Zelen and the leukaemia remissions of Freireich.

use stataxis_core::{Cell, Column, Table};
use stataxis_stats::quality::life::{fit, life, Model};
use stataxis_stats::quality::survival::{compare, kaplan_meier, reached, restricted_mean, survival, Lives, Weights};

const Z: f64 = 1.959_963_984_540_054;
const BEARINGS: [f64; 23] = [17.88, 28.92, 33.00, 41.52, 42.12, 45.60, 48.40, 51.84, 51.96, 54.12, 55.56, 67.80, 68.64, 68.64, 68.88, 84.12, 93.12, 98.64, 105.12, 105.84, 127.92, 128.04, 173.40];
const TREATED: [f64; 21] = [6.0, 6.0, 6.0, 7.0, 10.0, 13.0, 16.0, 22.0, 23.0, 6.0, 9.0, 10.0, 11.0, 17.0, 19.0, 20.0, 25.0, 32.0, 32.0, 34.0, 35.0];
const PLACEBO: [f64; 21] = [1.0, 1.0, 2.0, 2.0, 3.0, 4.0, 4.0, 5.0, 5.0, 8.0, 8.0, 8.0, 8.0, 11.0, 11.0, 12.0, 12.0, 15.0, 17.0, 22.0, 23.0];

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol * b.abs().max(1.0), "{a} != {b}");
}
fn all(v: &[f64; 3], w: [f64; 3], tol: f64) {
    v.iter().zip(w).for_each(|(a, b)| close(*a, b, tol));
}
fn bearings(end: f64) -> Lives {
    Lives { name: String::new(), time: BEARINGS.iter().map(|t| t.min(end)).collect(), failed: BEARINGS.iter().map(|t| *t < end).collect() }
}
fn groups() -> Vec<Lives> {
    vec![Lives { name: "6-MP".into(), time: TREATED.to_vec(), failed: (0..21).map(|i| i < 9).collect() }, Lives { name: "Placebo".into(), time: PLACEBO.to_vec(), failed: vec![true; 21] }]
}
fn remissions() -> Table {
    let g = groups();
    let text = |f: &dyn Fn(&Lives, usize) -> &'static str| g.iter().flat_map(|l| (0..21).map(move |i| Some(f(l, i)))).collect::<Vec<_>>();
    Table::new(vec![
        Column::numeric("semanas", g.iter().flat_map(|l| l.time.clone()).collect()),
        Column::text("estado", &text(&|l, i| if l.failed[i] { "recaida" } else { "censurado" })),
        Column::text("grupo", &text(&|l, _| if l.name == "Placebo" { "placebo" } else { "tratado" })),
    ])
}

#[test]
fn weibull_with_and_without_censoring() {
    let f = fit(Model::Weibull, &bearings(1e9)).unwrap();
    close(f.log_likelihood, -113.691_959_087_696_7, 1e-9);
    let p = f.named(Z);
    close(p[0].1[0], 2.101_846_448, 1e-6);
    close(p[1].1[0], 81.874_527_4, 1e-6);
    all(&f.percentile(Z, 0.1), [28.065_072_309, 18.056_432_151, 43.621_479_434], 1e-5);
    all(&f.percentile(Z, 0.01), [9.175_758_333, 4.275_601_691, 19.691_857_910], 1e-5);
    all(&f.mean(Z), [72.515_327_657, 59.059_598_088, 89.036_717_408], 1e-5);
    all(&f.reliability(Z, 50.0), [0.701_402_239, 0.518_797_553, 0.825_564_607], 1e-5);
    // The same lives with the test stopped at 100 million revolutions.
    let f = fit(Model::Weibull, &bearings(100.0)).unwrap();
    close(f.log_likelihood, -91.933_964_142_141_55, 1e-9);
    let p = f.named(Z);
    close(p[0].1[0], 2.239_408_565, 1e-5);
    close(p[1].1[0], 80.312_485_729, 1e-5);
    all(&f.percentile(Z, 0.5), [68.187_416_891, 54.810_432_422, 84.829_176_067], 1e-5);
    all(&f.mean(Z), [71.132_862_212, 57.857_696_616, 87.453_949_647], 1e-5);
}

#[test]
fn other_life_distributions() {
    let cases = [
        (Model::Lognormal, -113.128_554_337_836, -91.190_173_236_081),
        (Model::Exponential, -121.433_768_294_467, -97.858_687_157_747),
        (Model::Loglogistic, -113.373_011_796_209, -91.196_807_989_754),
        (Model::Weibull3, -112.850_243_399_974, -91.205_983_657_264),
    ];
    for (m, whole, cut) in cases {
        close(fit(m, &bearings(1e9)).unwrap().log_likelihood, whole, 1e-8);
        close(fit(m, &bearings(100.0)).unwrap().log_likelihood, cut, 1e-8);
    }
    let p = fit(Model::Weibull3, &bearings(1e9)).unwrap().named(Z);
    close(p[0].1[0], 1.593_999_5, 1e-5);
    close(p[1].1[0], 63.872_345_9, 1e-5);
    close(p[2].1[0], 14.878_344_9, 1e-5);
    let p = fit(Model::Lognormal, &bearings(1e9)).unwrap().named(Z);
    close(p[0].1[0], 4.150_382_688_327, 1e-9);
    close(p[1].1[0], 0.521_686_511_302, 1e-8);
    let p = fit(Model::Loglogistic, &bearings(1e9)).unwrap().named(Z);
    close(p[0].1[0], 3.346_580_08, 1e-7);
    close(p[1].1[0], 63.994_711_23, 1e-7);
}

#[test]
fn kaplan_meier_curve() {
    let g = groups();
    let k = kaplan_meier(&g[0].time, &g[0].failed, 0.95);
    let fails: Vec<_> = k.iter().filter(|s| s.failures > 0).collect();
    let s = [0.857_142_857, 0.806_722_689, 0.752_941_176, 0.690_196_078, 0.627_450_98, 0.537_815_126, 0.448_179_272];
    let e = [0.076_360_355, 0.086_935_285, 0.096_349_653, 0.106_814_708, 0.114_053_865, 0.128_233_752, 0.134_591_457];
    let low = [0.619_718, 0.563_147, 0.503_200, 0.431_610, 0.367_511, 0.267_779, 0.188_052];
    let high = [0.951_552, 0.922_809, 0.889_362, 0.849_066, 0.804_912, 0.746_791, 0.680_143];
    assert_eq!(fails.len(), 7);
    for (i, f) in fails.iter().enumerate() {
        close(f.survival, s[i], 1e-8);
        close(f.error, e[i], 1e-8);
        close(f.low, low[i], 1e-6);
        close(f.high, high[i], 1e-6);
    }
    let median = |s: &[_]| (reached(s, 0.5, |s| s.survival), reached(s, 0.5, |s| s.low), reached(s, 0.5, |s| s.high));
    assert_eq!(median(&k), (23.0, 13.0, f64::INFINITY));
    close(restricted_mean(&k), 23.287_394_958, 1e-9);
    let k = kaplan_meier(&g[1].time, &g[1].failed, 0.95);
    assert_eq!(median(&k), (8.0, 4.0, 11.0));
    close(restricted_mean(&k), 8.666_666_667, 1e-9);
}

#[test]
fn tests_between_curves() {
    let g = groups();
    for (w, stat, p) in [(Weights::LogRank, 16.792_940_989, 4.168_809_109e-5), (Weights::Wilcoxon, 13.457_852_050, 2.439_829_219e-4), (Weights::TaroneWare, 15.123_575_302, 1.006_978_844e-4)] {
        let (s, q, _) = compare(&g, w).unwrap();
        close(s, stat, 1e-9);
        assert!((q / p - 1.0).abs() < 1e-7, "{q} {p}");
    }
    let part = |r: std::ops::Range<usize>| Lives { name: String::new(), time: PLACEBO[r.clone()].to_vec(), failed: vec![true; r.len()] };
    let (s, _, _) = compare(&[g[0].clone(), part(0..10), part(10..21)], Weights::LogRank).unwrap();
    close(s, 52.340_677_928, 1e-9);
}

#[test]
fn full_analyses_and_bad_requests() {
    let t = remissions();
    let base = serde_json::json!({ "time": "semanas", "status": "estado", "failed": "recaida", "group": "grupo", "times": [10] });
    let r = survival(&t, &serde_json::from_value(base.clone()).unwrap()).unwrap();
    assert_eq!((r.charts.len(), r.tables[0].rows.len()), (2, 2));
    assert!(matches!(r.tables[0].rows[1][4], Cell::Num(v) if v == 23.0));
    for d in ["weibull", "weibull3", "exponential", "lognormal", "loglogistic"] {
        let mut p = base.clone();
        p["distribution"] = d.into();
        match life(&t, &serde_json::from_value(p).unwrap()) {
            Ok(r) => assert!(r.charts.len() == 3 && !r.interpretation.is_empty(), "{d}"),
            // The first relapses come at once: there is no threshold to find.
            Err(_) => assert_eq!(d, "weibull3"),
        }
    }
    for (k, v) in [("failed", serde_json::json!(null)), ("failed", "nada".into()), ("percentiles", serde_json::json!([0])), ("confidence", 2.into()), ("time", "estado".into())] {
        let mut p = base.clone();
        p[k] = v;
        assert!(life(&t, &serde_json::from_value(p).unwrap()).is_err(), "{k}");
    }
}
