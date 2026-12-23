//! Quality control against published examples and values of other tools.

use stataxis_core::{Cell, Column, Table};
use stataxis_stats::quality::acceptance::{acceptance, at_most, design, AcceptanceParams};
use stataxis_stats::quality::capability::capability;
use stataxis_stats::quality::control::{broken_rules, control, Rules};
use stataxis_stats::quality::gage::{gage, GageParams};
use stataxis_stats::quality::{c4, range_constants};

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol * b.abs().max(1e-12), "{a} is not {b}");
}

fn parse<T: serde::de::DeserializeOwned>(v: serde_json::Value) -> T {
    serde_json::from_value(v).unwrap()
}

/// Piston rings of Montgomery, first six subgroups.
const RINGS: [[f64; 5]; 6] = [
    [74.030, 74.002, 74.019, 73.992, 74.008],
    [73.995, 73.992, 74.001, 74.011, 74.004],
    [73.988, 74.024, 74.021, 74.005, 74.002],
    [74.002, 73.996, 73.993, 74.015, 74.009],
    [73.992, 74.007, 74.015, 73.989, 74.014],
    [74.009, 73.994, 73.997, 73.985, 73.993],
];

fn rings() -> Table {
    Table::new(vec![Column::numeric("x", RINGS.concat())])
}

fn limits(r: &stataxis_core::AnalysisResult, row: usize) -> [f64; 3] {
    let t = r.tables.iter().find(|t| t.id == "limits").unwrap();
    [1, 2, 3].map(|c| t.rows[row][c].as_f64().unwrap_or(f64::NAN))
}

#[test]
fn constants_of_the_range_and_the_deviation() {
    // Integration of the distribution of the range in scipy.
    for (n, d2, d3, c) in [(2, 1.128379167, 0.852502466, 0.797884561), (5, 2.325928947, 0.864081941, 0.939985603), (10, 3.077505462, 0.797050674, 0.972659274), (25, 3.930629220, 0.708440766, 0.989640376)] {
        let r = range_constants(n);
        close(r.0, d2, 1e-8);
        close(r.1, d3, 1e-6);
        close(c4(n as f64), c, 1e-8);
    }
}

#[test]
fn charts_of_means() {
    let r = control(&rings(), &parse(serde_json::json!({ "chart": "xbar_r", "columns": ["x"] }))).unwrap();
    let l = limits(&r, 0);
    close(l[1], 74.00346667, 1e-9);
    close(l[2], 74.01932920, 1e-8);
    let l = limits(&r, 1);
    assert_eq!(l[0], 0.0);
    close(l[1], 0.0275, 1e-8);
    close(l[2], 0.0581487256, 1e-6);
    let r = control(&rings(), &parse(serde_json::json!({ "chart": "xbar_s", "columns": ["x"] }))).unwrap();
    close(limits(&r, 0)[0], 73.98752114, 1e-8);
    close(limits(&r, 1)[2], 0.0233379073, 1e-6);
}

/// Montgomery, example of the tabular CUSUM: the mean moves after the twentieth value.
const SHIFT: [f64; 30] = [9.45, 7.99, 9.29, 11.66, 12.16, 10.18, 8.04, 11.46, 9.20, 10.34, 9.03, 11.47, 10.51, 9.40, 10.08, 9.37, 10.62, 10.31, 8.52, 10.84, 10.90, 9.33, 12.29, 11.50, 10.60, 11.08, 10.38, 11.62, 11.31, 10.52];

#[test]
fn small_shifts() {
    let t = Table::new(vec![Column::numeric("x", SHIFT.to_vec())]);
    let value = |r: &stataxis_core::AnalysisResult, row: usize| r.tables.iter().find(|t| t.id == "points").unwrap().rows[row][2].as_f64().unwrap();
    let r = control(&t, &parse(serde_json::json!({ "chart": "cusum", "columns": ["x"], "size": 1, "center": 10.0, "sigma": 1.0 }))).unwrap();
    close(value(&r, 28), 5.28, 1e-9);
    assert_eq!(r.metric("signals"), Some(2.0));
    let r = control(&t, &parse(serde_json::json!({ "chart": "ewma", "columns": ["x"], "size": 1, "center": 10.0, "sigma": 1.0, "lambda": 0.1, "width": 2.7 }))).unwrap();
    close(value(&r, 0), 9.945, 1e-9);
    close(value(&r, 29), 10.634141109, 1e-9);
    // Published limits at the end: 9.38 and 10.62.
    close(limits(&control(&t, &parse(serde_json::json!({ "chart": "i_mr", "columns": ["x"] }))).unwrap(), 1)[1], 1.353448276, 1e-8);
    assert!(r.metric("signals").unwrap() >= 1.0);
}

#[test]
fn attributes() {
    // Montgomery, orange juice cans: 30 samples of 50.
    let d = [12, 15, 8, 10, 4, 7, 16, 9, 14, 10, 5, 6, 17, 12, 22, 8, 10, 5, 13, 11, 20, 18, 24, 15, 9, 12, 7, 13, 9, 6];
    let t = Table::new(vec![Column::numeric("d", d.iter().map(|d| f64::from(*d)).collect())]);
    let r = control(&t, &parse(serde_json::json!({ "chart": "p", "counts": "d", "inspected_size": 50.0, "rules": "limits" }))).unwrap();
    let l = limits(&r, 0);
    assert!((l[0] - 0.0524).abs() < 1e-4 && (l[1] - 0.2313).abs() < 1e-4 && (l[2] - 0.4102).abs() < 1e-4);
    // Samples 15 and 23.
    assert_eq!(r.metric("signals"), Some(2.0));
    let r = control(&t, &parse(serde_json::json!({ "chart": "c", "counts": "d" }))).unwrap();
    let c = 347.0 / 30.0;
    close(limits(&r, 0)[2], c + 3.0 * f64::sqrt(c), 1e-12);
    assert!(control(&t, &parse(serde_json::json!({ "chart": "np", "counts": "d", "inspected_size": 20.0 }))).is_err());
}

#[test]
fn hotelling() {
    let rows = [[2.0, 3.1, 1.0], [2.4, 3.0, 1.4], [1.9, 2.7, 1.1], [2.2, 3.3, 0.9], [2.6, 3.6, 1.3], [2.1, 2.9, 1.2], [1.8, 2.8, 0.8], [2.3, 3.2, 1.5], [2.5, 3.1, 1.0], [4.0, 2.0, 1.1]];
    let t = Table::new((0..3).map(|j| Column::numeric(["a", "b", "c"][j], rows.iter().map(|r| r[j]).collect())).collect());
    let r = control(&t, &parse(serde_json::json!({ "chart": "t2", "columns": ["a", "b", "c"], "size": 1, "alpha": 0.01 }))).unwrap();
    let p = &r.tables.iter().find(|t| t.id == "points").unwrap().rows;
    close(p[0][2].as_f64().unwrap(), 0.6318807998, 1e-8);
    close(p[9][2].as_f64().unwrap(), 7.854758563, 1e-8);
    close(r.metric("limit").unwrap(), 6.724733867, 1e-7);
    assert_eq!(r.metric("signals"), Some(1.0));
}

#[test]
fn rules_of_zones() {
    let at = |z: &[f64], rules: Rules, rule: usize| broken_rules(z, rules, 3.0)[rule].1.clone();
    assert_eq!(at(&[0.0, 3.1, -3.2, 2.9], Rules::Limits, 0), [1, 2]);
    assert_eq!(at(&[2.1, 0.0, 2.2, -2.3, 2.4], Rules::WesternElectric, 1), [2, 4]);
    assert_eq!(at(&[1.1, 1.2, -0.5, 1.3, 1.4, 0.2], Rules::WesternElectric, 2), [4]);
    assert_eq!(at(&[0.1; 9], Rules::WesternElectric, 3), [7, 8]);
    assert_eq!(at(&[0.1; 9], Rules::Nelson, 1), [8]);
    assert_eq!(at(&[-1.0, -0.6, -0.2, 0.1, 0.4, 0.9, 0.8], Rules::Nelson, 2), [5]);
    let zigzag: Vec<f64> = (0..14).map(|i| if i % 2 == 0 { 0.5 } else { -0.4 }).collect();
    assert_eq!(at(&zigzag, Rules::Nelson, 3), [13]);
    assert_eq!(at(&[0.3; 15], Rules::Nelson, 6), [14]);
    assert_eq!(at(&[1.5, -1.5, 1.2, 1.3, -1.1, -1.6, 1.4, 1.2], Rules::Nelson, 7), [7]);
}

#[test]
fn indexes_of_capability() {
    let r = capability(&rings(), &parse(serde_json::json!({ "columns": ["x"], "lower": 73.95, "upper": 74.05, "target": 74.0 }))).unwrap();
    close(r.metric("cp").unwrap(), 1.443736652, 1e-8);
    close(r.metric("cpk").unwrap(), 1.343637578, 1e-7);
    close(r.metric("pp").unwrap(), 1.440992552, 1e-8);
    close(r.metric("ppk").unwrap(), 1.341083735, 1e-7);
    close(r.metric("ppm").unwrap(), 30.59395683, 1e-6);
    let rows = &r.tables[0].rows;
    close(rows[0][2].as_f64().unwrap(), 1.03779923, 1e-7);
    close(rows[0][3].as_f64().unwrap(), 1.84898078, 1e-7);
    let cpm = rows.iter().find(|r| r[0] == Cell::from("Cpm")).unwrap();
    close(cpm[1].as_f64().unwrap(), 1.401930385, 1e-7);
    // Only one limit, and a distribution other than the normal.
    let r = capability(&rings(), &parse(serde_json::json!({ "columns": ["x"], "upper": 74.05, "family": "lognormal" }))).unwrap();
    assert!(r.metric("cpk").is_none() && r.metric("pp").is_none());
    assert!((r.metric("ppk").unwrap() - 1.341).abs() < 0.03);
}

#[test]
fn gage_study_of_the_manual() {
    // Ten parts, three operators and three trials of the reference manual of measurement systems.
    let data: [[f64; 10]; 9] = [
        [0.29, -0.56, 1.34, 0.47, -0.80, 0.02, 0.59, -0.31, 2.26, -1.36],
        [0.41, -0.68, 1.17, 0.50, -0.92, -0.11, 0.75, -0.20, 1.99, -1.25],
        [0.64, -0.58, 1.27, 0.64, -0.84, -0.21, 0.66, -0.17, 2.01, -1.31],
        [0.08, -0.47, 1.19, 0.01, -0.56, -0.20, 0.47, -0.63, 1.80, -1.68],
        [0.25, -1.22, 0.94, 1.03, -1.20, 0.22, 0.55, 0.08, 2.12, -1.62],
        [0.07, -0.68, 1.34, 0.20, -1.28, 0.06, 0.83, -0.34, 2.19, -1.50],
        [0.04, -1.38, 0.88, 0.14, -1.46, -0.29, 0.02, -0.46, 1.77, -1.49],
        [-0.11, -1.13, 1.09, 0.20, -1.07, -0.67, 0.01, -0.56, 1.45, -1.77],
        [-0.15, -0.96, 0.67, 0.11, -1.45, -0.49, 0.21, -0.49, 1.87, -2.16],
    ];
    let (mut y, mut part, mut op) = (vec![], vec![], vec![]);
    for (i, row) in data.iter().enumerate() {
        for (j, v) in row.iter().enumerate() {
            y.push(*v);
            part.push((j + 1) as f64);
            op.push(Some(["A", "B", "C"][i / 3]));
        }
    }
    let t = Table::new(vec![Column::numeric("y", y), Column::numeric("pieza", part), Column::text("operador", &op)]);
    let r = gage(&t, &parse::<GageParams>(serde_json::json!({ "measure": "y", "part": "pieza", "operator": "operador" }))).unwrap();
    // Published: 27.86 % of the study variation, deviations 0.199933 and 0.226838, and four categories.
    assert!((r.metric("grr").unwrap() - 0.2786).abs() < 5e-5);
    assert!((r.metric("sigma_grr").unwrap() - 0.199933f64.hypot(0.226838)).abs() < 1e-6);
    assert_eq!(r.metric("ndc"), Some(4.0));
    let sd = |i: usize| r.tables[0].rows[i][3].as_f64().unwrap();
    assert!((sd(1) - 0.199933).abs() < 1e-6 && (sd(2) - 0.226838).abs() < 1e-6 && (sd(3) - 1.04233).abs() < 1e-5);
    let f = |i: usize| r.tables[1].rows[i][4].as_f64().unwrap();
    assert!((f(0) - 245.614).abs() < 1e-2 && (f(1) - 39.617).abs() < 1e-2);
}

#[test]
fn plans_of_acceptance() {
    // Exhaustive search with the exact distributions in scipy.
    let p = |v| parse::<AcceptanceParams>(v);
    assert_eq!(design(&p(serde_json::json!({}))).unwrap(), (110, 3));
    assert_eq!(design(&p(serde_json::json!({ "lot": 500 }))).unwrap(), (83, 2));
    assert_eq!(design(&p(serde_json::json!({ "aql": 0.02, "ltpd": 0.08 }))).unwrap(), (98, 4));
    close(1.0 - at_most(3, 110, 0.01, None), 0.0250381464, 1e-7);
    close(at_most(2, 83, 0.06, Some(500)), 0.0973311608, 1e-7);
    let r = acceptance(&p(serde_json::json!({ "plan": "variables" }))).unwrap();
    close(r.metric("k").unwrap(), 1.89266673, 1e-8);
    assert_eq!(r.metric("n"), Some(41.0));
    let r = acceptance(&p(serde_json::json!({ "plan": "variables", "known_sigma": true }))).unwrap();
    assert_eq!(r.metric("n"), Some(15.0));
}
