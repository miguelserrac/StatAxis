//! Design of experiments against published examples and values of other tools.

use stataxis_core::{AnalysisResult, Cell, ChartData, Column, RunContext, Status, Table};
use stataxis_models::doe::{desirability, mixture, screening, surface, taguchi};

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol * b.abs().max(1e-12), "{a} is not {b}");
}

fn parse<T: serde::de::DeserializeOwned>(v: serde_json::Value) -> T {
    serde_json::from_value(v).unwrap()
}

fn cell(r: &AnalysisResult, table: &str, row: &str, col: usize) -> f64 {
    let t = r.tables.iter().find(|t| t.id == table).unwrap_or_else(|| panic!("{table}"));
    let r = t.rows.iter().find(|r| matches!(&r[0], Cell::Text(s) if s.replace(['\u{e000}', '\u{e002}'], "").trim() == row)).unwrap_or_else(|| panic!("{row}: {:?}", t.rows));
    r[col].as_f64().unwrap_or(f64::NAN)
}

fn metric(r: &AnalysisResult, key: &str) -> f64 {
    r.metrics.iter().find(|m| m.key == key).and_then(|m| m.value.as_f64()).unwrap_or(f64::NAN)
}

/// Chemical process of Montgomery: central composite design with 13 runs.
fn process() -> Table {
    let c = |n: &str, v: [f64; 13]| Column::numeric(n, v.to_vec());
    Table::new(vec![
        c("time", [80.0, 80.0, 90.0, 90.0, 85.0, 85.0, 85.0, 85.0, 85.0, 92.07, 77.93, 85.0, 85.0]),
        c("temp", [170.0, 180.0, 170.0, 180.0, 175.0, 175.0, 175.0, 175.0, 175.0, 175.0, 175.0, 182.07, 167.93]),
        c("yield", [76.5, 77.0, 78.0, 79.5, 79.9, 80.3, 80.0, 79.7, 79.8, 78.4, 75.6, 78.5, 77.0]),
        c("viscosity", [62.0, 60.0, 66.0, 59.0, 72.0, 69.0, 68.0, 70.0, 71.0, 68.0, 71.0, 58.0, 57.0]),
        c("weight", [2940.0, 3470.0, 3680.0, 3890.0, 3480.0, 3200.0, 3410.0, 3290.0, 3500.0, 3360.0, 3020.0, 3360.0, 3150.0]),
    ])
}

#[test]
fn quadratic_surface() {
    let p = parse(serde_json::json!({ "response": "yield", "factors": ["time", "temp"] }));
    let r = surface::surface(&process(), &p, &RunContext::default()).unwrap();
    // Coefficients of statsmodels, in coded and in natural units.
    for (name, coded, se, natural) in [("(Intercepto)", 79.9399546064, 0.1190886195, -1430.6884382), ("time", 0.9950502526, 0.094154931, 7.8088651722), ("temp", 0.5152027956, 0.094154931, 13.271744536), ("time:temp", 0.25, 0.1331451267, 0.01), ("time^2", -1.3764492826, 0.1009841688, -0.055057971304), ("temp^2", -1.0013359984, 0.1009841688, -0.040053439935)] {
        close(cell(&r, "coefficients", name, 1), coded, 1e-8);
        close(cell(&r, "coefficients", name, 2), se, 1e-8);
        close(cell(&r, "coefficients", name, 5), natural, 1e-7);
    }
    close(metric(&r, "r2"), 0.9827306765, 1e-9);
    close(metric(&r, "f_p"), 5.147030431e-6, 1e-6);
    // Published: maximum of 80.21 at 86.95 minutes and 176.53 degrees.
    close(cell(&r, "stationary", "time", 2), 0.389230433, 1e-8);
    close(cell(&r, "stationary", "temp", 2), 0.3058465914, 1e-8);
    close(cell(&r, "stationary", "yield", 1), 80.2123930362, 1e-10);
    close(cell(&r, "optimum", "time", 1), 86.946152, 1e-6);
    close(metric(&r, "optimum"), 80.2123930362, 1e-9);
    let values: Vec<f64> = r.tables.iter().find(|t| t.id == "canonical").unwrap().rows.iter().map(|r| r[0].as_f64().unwrap()).collect();
    assert!(values.iter().any(|v| (v + 1.4142867265).abs() < 1e-8) && values.iter().any(|v| (v + 0.9634985545).abs() < 1e-8));
    // Lack of fit.
    close(cell(&r, "anova", "Falta de ajuste", 4), 1.7885125385, 1e-8);
    close(cell(&r, "anova", "Falta de ajuste", 5), 0.2885639882, 1e-8);
    let Some(ChartData::Contour { lines, points, .. }) = r.charts.iter().map(|c| &c.data).find(|d| matches!(d, ChartData::Contour { .. })) else { panic!() };
    assert!(lines.len() > 5 && points.len() == 2);
    let linear = parse(serde_json::json!({ "response": "yield", "factors": ["time", "temp"], "order": "linear" }));
    let r = surface::surface(&process(), &linear, &RunContext::default()).unwrap();
    assert!(r.assumptions.iter().any(|a| a.key == "lack_of_fit" && a.status == Status::Violated && a.action.is_some()));
}

#[test]
fn several_responses() {
    let p = parse(serde_json::json!({ "factors": ["time", "temp"], "responses": [
        { "column": "yield", "goal": "max", "low": 70, "high": 80 },
        { "column": "viscosity", "goal": "target", "low": 62, "target": 65, "high": 68 },
        { "column": "weight", "goal": "min", "low": 3200, "high": 3400 },
    ] }));
    let r = desirability::desirability(&process(), &p, &RunContext::default()).unwrap();
    // Maximum of the same function with a grid and Nelder-Mead in scipy.
    close(metric(&r, "desirability"), 0.9430528558, 1e-5);
    close(cell(&r, "factors", "time", 2), -0.2241111, 1e-2);
    close(cell(&r, "responses", "viscosity", 4), 65.0, 1e-3);
}

fn filtration(centers: &[f64]) -> Table {
    let y = [45.0, 71.0, 48.0, 65.0, 68.0, 60.0, 80.0, 65.0, 43.0, 100.0, 45.0, 104.0, 75.0, 86.0, 70.0, 96.0];
    let mut c: Vec<Column> = (0..4).map(|j| Column::numeric(["A", "B", "C", "D"][j], (0..16).map(|i| if i >> j & 1 == 1 { 30.0 } else { 10.0 }).chain(centers.iter().map(|_| 20.0)).collect())).collect();
    c.push(Column::numeric("rate", y.iter().chain(centers).copied().collect()));
    Table::new(c)
}

#[test]
fn effects_without_replicates() {
    let p = parse(serde_json::json!({ "response": "rate", "factors": ["A", "B", "C", "D"], "order": 4 }));
    let r = screening::screening(&filtration(&[]), &p, &RunContext::default()).unwrap();
    // Published effects of the filtration rate and Lenth's method.
    for (n, v) in [("A", 21.625), ("B", 3.125), ("C", 9.875), ("D", 14.625), ("A × C", -18.125), ("A × D", 16.625), ("A × B × D", 4.125), ("A × B × C × D", 1.375)] {
        close(cell(&r, "effects", n, 1), v, 1e-10);
    }
    close(metric(&r, "pse"), 2.625, 1e-10);
    close(metric(&r, "limit"), 6.7477773185, 1e-8);
    close(cell(&r, "effects", "A", 4), 0.00042947639, 1e-6);
    assert_eq!(metric(&r, "significant"), 5.0);
}

#[test]
fn effects_with_centre_points() {
    let p = parse(serde_json::json!({ "response": "rate", "factors": ["A", "B", "C", "D"] }));
    let r = screening::screening(&filtration(&[]), &p, &RunContext::default()).unwrap();
    close(cell(&r, "effects", "A", 2), 2.5279685520, 1e-9);
    close(cell(&r, "effects", "A", 4), 0.00035958916839, 1e-8);
    close(metric(&r, "sigma"), 5.0559371040, 1e-9);
    let r = screening::screening(&filtration(&[73.0, 75.0, 66.0, 69.0]), &p, &RunContext::default()).unwrap();
    close(metric(&r, "sigma"), 4.6979051182, 1e-9);
    let c = &r.tables.iter().find(|t| t.id == "curvature").unwrap().rows[0];
    close(c[2].as_f64().unwrap(), -0.6875, 1e-10);
    close(c[3].as_f64().unwrap(), 0.8001018780, 1e-8);
}

#[test]
fn half_fraction_names_its_aliases() {
    let t = filtration(&[]);
    // The half with D = ABC.
    let keep: Vec<usize> = (0..16usize).filter(|i| i.count_ones() % 2 == 0).collect();
    let cols = t.columns.iter().map(|c| { let v = t.numeric(&c.name).unwrap(); Column::numeric(c.name.clone(), keep.iter().map(|i| v[*i]).collect()) }).collect();
    let p = parse(serde_json::json!({ "response": "rate", "factors": ["A", "B", "C", "D"] }));
    let r = screening::screening(&Table::new(cols), &p, &RunContext::default()).unwrap();
    // Published effects of the half fraction.
    for (n, v, also) in [("A", 19.0, ""), ("B", 1.5, ""), ("C", 14.0, ""), ("D", 16.5, ""), ("A × B", -1.0, "C × D"), ("A × C", -18.5, "B × D"), ("A × D", 19.0, "B × C")] {
        close(cell(&r, "effects", n, 1), v, 1e-10);
        let t = &r.tables[0];
        let row = t.rows.iter().find(|r| r[0] == Cell::from(n)).unwrap();
        assert_eq!(row[6], Cell::from(also));
    }
}

#[test]
fn yarn_mixture() {
    // Cornell's yarn elongation: published 11.7, 9.4, 16.4, 19.0, 11.4 and -9.6.
    let p = [([1.0, 0.0, 0.0], vec![11.0, 12.4]), ([0.5, 0.5, 0.0], vec![15.0, 14.8, 16.1]), ([0.0, 1.0, 0.0], vec![8.8, 10.0]), ([0.0, 0.5, 0.5], vec![10.0, 9.7, 11.8]), ([0.0, 0.0, 1.0], vec![16.8, 16.0]), ([0.5, 0.0, 0.5], vec![17.7, 16.4, 16.6])];
    let mut c = vec![vec![]; 4];
    for (x, y) in &p {
        for y in y {
            (0..3).for_each(|j| c[j].push(100.0 * x[j]));
            c[3].push(*y);
        }
    }
    let t = Table::new(["a", "b", "c", "y"].iter().zip(c).map(|(n, v)| Column::numeric(*n, v)).collect());
    let q = parse(serde_json::json!({ "response": "y", "components": ["a", "b", "c"] }));
    let r = mixture::mixture(&t, &q, &RunContext::default()).unwrap();
    for (n, b, se) in [("a", 11.7, 0.6036923425), ("b", 9.4, 0.6036923425), ("c", 16.4, 0.6036923425), ("a:b", 19.0, 2.6082490224), ("a:c", 11.4, 2.6082490224), ("b:c", -9.6, 2.6082490224)] {
        close(cell(&r, "coefficients", n, 1), b, 1e-9);
        close(cell(&r, "coefficients", n, 2), se, 1e-8);
    }
    close(metric(&r, "sigma"), 0.8537498983, 1e-8);
    close(metric(&r, "r2"), 0.9513555200, 1e-8);
    close(metric(&r, "f_p"), 1.2023825376e-5, 1e-7);
    close(metric(&r, "optimum"), 17.3844298246, 1e-8);
    close(cell(&r, "optimum", "a", 2), 0.2938596535, 1e-3);
}

#[test]
fn signal_to_noise_ratios() {
    let y = [[19.8, 20.4, 20.1], [21.9, 22.6, 22.2], [20.3, 18.7, 19.9], [24.0, 23.1, 23.8], [22.4, 25.0, 23.3], [18.9, 19.5, 19.2], [26.1, 25.2, 25.8], [21.7, 22.9, 20.5], [23.6, 23.9, 23.7]];
    let f = [[1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0], [1.0, 2.0, 3.0, 1.0, 2.0, 3.0, 1.0, 2.0, 3.0], [1.0, 2.0, 3.0, 2.0, 3.0, 1.0, 3.0, 1.0, 2.0]];
    let mut c: Vec<Column> = ["A", "B", "C"].iter().zip(f).map(|(n, v)| Column::numeric(*n, v.to_vec())).collect();
    c.extend((0..3).map(|j| Column::numeric(format!("y{j}"), y.iter().map(|r| r[j]).collect())));
    let t = Table::new(c);
    // Means of the ratios of numpy.
    for (signal, a, best, predicted) in [("larger", [26.2812581, 26.8500402, 27.4684248], ["3", "1", "2"], 28.2808019267), ("smaller", [-26.2901551, -26.8644768, -27.4816391], ["1", "3", "1"], -25.0354573011), ("nominal", [33.3337476, 31.7122408, 34.6498154], ["3", "3", "2"], 41.9323209404)] {
        let p = parse(serde_json::json!({ "responses": ["y0", "y1", "y2"], "factors": ["A", "B", "C"], "signal": signal }));
        let r = taguchi::taguchi(&t, &p, &RunContext::default()).unwrap();
        (0..3).for_each(|l| close(cell(&r, "ratios", "A", 1 + l), a[l], 1e-8));
        close(metric(&r, "predicted"), predicted, 1e-9);
        let rows = &r.tables.iter().find(|t| t.id == "ratios").unwrap().rows;
        assert_eq!(rows.iter().map(|r| r[6].clone()).collect::<Vec<_>>(), best.map(Cell::from).to_vec());
    }
}
