//! Constants from NIST's reference datasets, statsmodels 0.15 and scipy 1.18.

use stataxis_core::{AnalysisResult, Column, RunContext, Status, Table};
use stataxis_models::{curve, general, glm, subsets};

fn close(a: f64, b: f64, tolerance: f64) {
    assert!((a - b).abs() <= tolerance * b.abs().max(1e-12), "{a} != {b}");
}

fn cell(r: &AnalysisResult, table: &str, row: usize, column: usize) -> f64 {
    r.tables.iter().find(|t| t.id == table).unwrap().rows[row][column].as_f64().unwrap()
}

fn table(columns: &[(&str, Vec<f64>)]) -> Table {
    Table::new(columns.iter().map(|(n, v)| Column::numeric(*n, v.clone())).collect())
}

fn run<P: serde::de::DeserializeOwned>(f: fn(&Table, &P, &RunContext) -> stataxis_core::Result<AnalysisResult>, t: &Table, p: serde_json::Value) -> AnalysisResult {
    f(t, &serde_json::from_value(p).unwrap(), &RunContext::default()).unwrap()
}

fn stackloss() -> Table {
    let v: [[f64; 4]; 21] = [
        [42., 80., 27., 89.], [37., 80., 27., 88.], [37., 75., 25., 90.], [28., 62., 24., 87.], [18., 62., 22., 87.], [18., 62., 23., 87.], [19., 62., 24., 93.],
        [20., 62., 24., 93.], [15., 58., 23., 87.], [14., 58., 18., 80.], [14., 58., 18., 89.], [13., 58., 17., 88.], [11., 58., 18., 82.], [12., 58., 19., 93.],
        [8., 50., 18., 89.], [7., 50., 18., 86.], [8., 50., 19., 72.], [8., 50., 19., 79.], [9., 50., 20., 80.], [15., 56., 20., 82.], [15., 70., 20., 91.],
    ];
    let c = |j: usize| v.iter().map(|r| r[j]).collect();
    table(&[("loss", c(0)), ("air", c(1)), ("water", c(2)), ("acid", c(3))])
}

fn growth() -> Table {
    let v = [(1., 10.2, 21.1), (1., 12.5, 25.3), (1., 9.1, 19.8), (1., 14.0, 26.9), (2., 11.0, 18.7), (2., 13.2, 22.9), (2., 15.1, 25.0), (2., 8.7, 15.2), (3., 10.5, 28.3), (3., 12.1, 29.9), (3., 16.0, 37.2), (3., 9.4, 26.4), (3., 13.3, 31.0)];
    table(&[("g", v.iter().map(|r| r.0).collect()), ("x", v.iter().map(|r| r.1).collect()), ("y", v.iter().map(|r| r.2).collect())])
}

/// NIST StRD, Misra1a, from its two certified starting points and from none.
#[test]
fn nonlinear_reaches_the_certified_values() {
    let y = vec![10.07, 14.73, 17.94, 23.93, 29.61, 35.18, 40.02, 44.82, 50.76, 55.05, 61.01, 66.40, 75.47, 81.78];
    let x = vec![77.6, 114.9, 141.1, 190.8, 239.9, 289.0, 332.8, 378.4, 434.8, 477.3, 536.8, 593.1, 689.1, 760.0];
    let t = table(&[("y", y), ("x", x)]);
    for start in ["b1 = 500; b2 = 0.0001", "b1 = 250; b2 = 0,0005", "b1 = 250"] {
        let r = run(curve::nonlinear, &t, serde_json::json!({ "response": "y", "expression": "b1*(1-exp(-b2*x))", "start": start }));
        for (row, value, sd) in [(0, 2.3894212918E+02, 2.7070075241E+00), (1, 5.5015643181E-04, 7.2668688436E-06)] {
            close(cell(&r, "parameters", row, 1), value, 1e-7);
            close(cell(&r, "parameters", row, 2), sd, 1e-5);
        }
        close(r.metric("sse").unwrap(), 1.2455138894E-01, 1e-8);
        assert_eq!(r.assumptions[0].status, Status::Ok);
    }
}

#[test]
fn curves_of_one_variable() {
    let t = growth();
    let r = run(curve::polynomial, &t, serde_json::json!({ "x": "x", "y": "y", "degree": 2 }));
    for (row, b, se) in [(0, 8.15892755246836, 40.45108687608177), (1, 1.15710557318011, 6.80444871242964), (2, 0.02200833394278, 0.27854394648513)] {
        close(cell(&r, "coefficients", row, 1), b, 1e-9);
        close(cell(&r, "coefficients", row, 2), se, 1e-9);
    }
    close(r.metric("f").unwrap(), 4.279051559436726, 1e-10);
    let r = run(curve::simple, &t, serde_json::json!({ "x": "x", "y": "y", "model": "exponential" }));
    close(cell(&r, "coefficients", 0, 1), 2.38091603182557, 1e-10);
    close(cell(&r, "coefficients", 1, 2), 0.02263476404209, 1e-10);
    close(r.metric("r2").unwrap(), 0.45646274236822215, 1e-10);
    // y = 3·x² is the best of all when the data come from it.
    let x: Vec<f64> = (1..=12).map(f64::from).collect();
    let t = table(&[("x", x.clone()), ("y", x.iter().enumerate().map(|(i, x)| 3.0 * x * x + if i % 2 == 0 { 0.4 } else { -0.4 }).collect())]);
    let r = run(curve::simple, &t, serde_json::json!({ "x": "x", "y": "y", "model": "auto" }));
    assert!(matches!(r.payload["model"].as_str().unwrap(), "squared_x" | "double_sqrt" | "multiplicative"), "{}", r.payload["model"]);
}

#[test]
fn robust_regression() {
    let t = stackloss();
    for (method, b, se, scale) in [
        ("huber", [-41.02649835240028, 0.82938433460011, 0.92606596619665, -0.12784672494579], [9.79189854134917, 0.1110052133545, 0.30293016310859, 0.12864961493537], 2.440536091721011),
        ("bisquare", [-42.28535077932965, 0.92755732275552, 0.6507176872143, -0.1123331537909], [9.50449192491867, 0.10774704716317, 0.29403871750934, 0.1248735596201], 2.281881334951164),
    ] {
        let r = run(glm::robust, &t, serde_json::json!({ "formula": "loss ~ air + water + acid", "method": method }));
        for i in 0..4 {
            close(cell(&r, "coefficients", i, 1), b[i], 1e-6);
            close(cell(&r, "coefficients", i, 2), se[i], 1e-6);
        }
        close(r.metric("scale").unwrap(), scale, 1e-6);
    }
}

#[test]
fn every_subset_is_compared() {
    let r = run(subsets::subsets, &stackloss(), serde_json::json!({ "formula": "loss ~ air + water + acid", "criterion": "cp", "per_size": 5 }));
    // The seven models and the empty one.
    assert_eq!(r.metric("models"), Some(8.0));
    let m = &r.tables[0].rows;
    assert_eq!(m[0][0], "air + water".into());
    close(cell(&r, "models", 0, 4), 0.8986232692781059, 1e-12);
    close(cell(&r, "models", 0, 5), 2.9473319066582704, 1e-10);
    close(cell(&r, "models", 1, 5), 4.0, 1e-10);
    close(cell(&r, "models", 6, 4), 0.11564599865263703, 1e-10);
}

#[test]
fn counts_and_probits() {
    let t = table(&[("y", vec![2., 3., 6., 7., 8., 9., 10., 12., 15.]), ("x", vec![-1., -1., 0., 0., 0., 0., 1., 1., 1.]), ("e", vec![1., 2., 1., 2., 1., 2., 1., 2., 1.])]);
    let r = run(glm::poisson, &t, serde_json::json!({ "formula": "y ~ x" }));
    close(cell(&r, "coefficients", 0, 1), 1.8892719956199, 1e-10);
    close(cell(&r, "coefficients", 1, 2), 0.1786866440831, 1e-9);
    close(r.metric("deviance").unwrap(), 2.93874673819795, 1e-10);
    close(r.metric("dispersion").unwrap(), 0.4145559643956517, 1e-9);
    close(r.metric("aic").unwrap(), 41.05185013618698, 1e-11);
    close(cell(&r, "terms", 0, 1), 18.420610716651666 - 2.93874673819795, 1e-10);
    let r = run(glm::poisson, &t, serde_json::json!({ "formula": "y ~ x", "exposure": "e" }));
    close(cell(&r, "coefficients", 1, 1), 0.75135401852981, 1e-9);
    close(r.metric("deviance").unwrap(), 9.260032842908595, 1e-10);
    let v: [[f64; 4]; 32] = [
        [2.66, 20., 0., 0.], [2.89, 22., 0., 0.], [3.28, 24., 0., 0.], [2.92, 12., 0., 0.], [4.0, 21., 0., 1.], [2.86, 17., 0., 0.], [2.76, 17., 0., 0.], [2.87, 21., 0., 0.],
        [3.03, 25., 0., 0.], [3.92, 29., 0., 1.], [2.63, 20., 0., 0.], [3.32, 23., 0., 0.], [3.57, 23., 0., 0.], [3.26, 25., 0., 1.], [3.53, 26., 0., 0.], [2.74, 19., 0., 0.],
        [2.75, 25., 0., 0.], [2.83, 19., 0., 0.], [3.12, 23., 1., 0.], [3.16, 25., 1., 1.], [2.06, 22., 1., 0.], [3.62, 28., 1., 1.], [2.89, 14., 1., 0.], [3.51, 26., 1., 0.],
        [3.54, 24., 1., 1.], [2.83, 27., 1., 1.], [3.39, 17., 1., 1.], [2.67, 24., 1., 0.], [3.65, 21., 1., 1.], [4.0, 23., 1., 1.], [3.1, 21., 1., 0.], [2.39, 19., 1., 1.],
    ];
    let c = |j: usize| v.iter().map(|r| r[j]).collect();
    let t = table(&[("gpa", c(0)), ("tuce", c(1)), ("psi", c(2)), ("grade", c(3))]);
    let r = run(glm::probit, &t, serde_json::json!({ "formula": "grade ~ gpa + tuce + psi" }));
    let (b, se) = ([-7.4523196482202, 1.625810039451809, 0.051728945507565, 1.426332342007138], [2.571558218840142, 0.689731394709417, 0.081194845852245, 0.586958871902407]);
    for i in 0..4 {
        close(cell(&r, "coefficients", i, 1), b[i], 1e-7);
        close(cell(&r, "coefficients", i, 2), se[i], 1e-6);
    }
    close(r.metric("mcfadden").unwrap(), 1.0 - 12.818804068889442 / 20.59172969661733, 1e-9);
    close(cell(&r, "coefficients", 1, 7), 0.36078629324382, 1e-7);
}

#[test]
fn covariates_adjust_the_means() {
    let r = run(general::general, &growth(), serde_json::json!({ "response": "y", "factors": ["g"], "covariates": ["x"] }));
    close(cell(&r, "anova", 0, 5), 414.881854, 1e-7);
    close(cell(&r, "anova", 1, 5), 289.086401, 1e-7);
    close(cell(&r, "slopes", 0, 2), 1.5569357207587255, 1e-10);
    close(cell(&r, "slopes", 0, 3), 0.07643784993727201, 1e-9);
    for (row, m, se) in [(0, 24.02352678882632, 0.3079566955698), (1, 20.34221214240901, 0.30580196779872), (2, 30.04740885501174, 0.27463208828781)] {
        close(cell(&r, "means", row, 4), m, 1e-10);
        close(cell(&r, "means", row, 5), se, 1e-9);
    }
    let parallel = r.assumptions.iter().find(|a| a.key == "parallel").unwrap();
    close(parallel.p_value.unwrap(), 0.96439, 1e-4);
}

/// Montgomery's batches nested in suppliers.
#[test]
fn nested_factors_and_components() {
    let batches = [[1., -1., 0.], [-2., -3., -4.], [-2., 0., 1.], [1., 4., 0.], [1., -2., -3.], [0., 4., 2.], [-1., 0., -2.], [0., 3., 2.], [2., 4., 0.], [-2., 0., 2.], [1., -1., 2.], [3., 2., 1.]];
    let mut c = [vec![], vec![], vec![]];
    for (i, b) in batches.iter().enumerate() {
        for v in b {
            c[0].push((i / 4) as f64);
            // The same four names inside every supplier.
            c[1].push((i % 4) as f64);
            c[2].push(*v);
        }
    }
    let [s, b, y] = c;
    let r = run(general::general, &table(&[("s", s), ("b", b), ("y", y)]), serde_json::json!({ "response": "y", "factors": ["s", "b"], "nested": ["b(s)"], "random": ["b"] }));
    for (row, ss, f, p) in [(0, 15.055555555555557, 0.9690107270560193, 0.41578309100026534), (1, 69.91666666666666, 2.9438596491228064, 0.016674156250007614)] {
        close(cell(&r, "anova", row, 2), ss, 1e-10);
        close(cell(&r, "anova", row, 5), f, 1e-9);
        close(cell(&r, "anova", row, 6), p, 1e-8);
    }
    close(cell(&r, "components", 0, 1), 1.709876543209876, 1e-9);
}

#[test]
fn repeated_measures_correct_the_sphericity() {
    let m = [[8., 7., 1., 6.], [9., 5., 2., 5.], [6., 2., 3., 8.], [5., 3., 1., 9.], [8., 4., 5., 8.], [7., 5., 6., 7.], [10., 2., 7., 2.], [12., 6., 8., 1.]];
    let mut c = [vec![], vec![], vec![]];
    for (s, row) in m.iter().enumerate() {
        for (k, v) in row.iter().enumerate() {
            c[0].push(s as f64);
            c[1].push(k as f64);
            c[2].push(*v);
        }
    }
    let [s, k, y] = c;
    let r = run(general::general, &table(&[("s", s), ("k", k), ("y", y)]), serde_json::json!({ "response": "y", "factors": ["s", "k"], "random": ["s"] }));
    close(cell(&r, "anova", 1, 5), 3.793806030969845, 1e-10);
    close(r.metric("epsilon_gg").unwrap(), 0.5328455527984737, 1e-9);
    close(r.metric("epsilon_hf").unwrap(), 0.6657636140973702, 1e-9);
    close(cell(&r, "sphericity", 0, 3), 0.0625841206869631, 1e-8);
    close(r.assumptions.iter().find(|a| a.key == "sphericity").unwrap().statistic.unwrap(), 0.1362480293725351, 1e-8);
}
