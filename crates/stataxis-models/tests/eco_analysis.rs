//! Complete econometric analyses, against statsmodels where it has them.

use serde_json::json;
use stataxis_core::table::{epoch_ms, ColumnData};
use stataxis_core::{AnalysisResult, Cell, Column, Result, RunContext, Status, Table};
use stataxis_models::eco_analysis::{cointegration, granger, regression_tests, vector_autoregression};
use stataxis_models::ts_analysis::{forecast, smooth};

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol * b.abs().max(1e-3), "{a} != {b}");
}

/// Reversed on purpose: every analysis must put the dates in order.
fn table() -> Table {
    let mut rows: Vec<Vec<f64>> = include_str!("macro.csv").lines().skip(1).map(|l| l.split(',').map(|v| v.parse().unwrap()).collect()).collect();
    rows.reverse();
    let days = rows.iter().map(|r| Some(epoch_ms(r[0] as i64, 3 * r[1] as i64 - 2, 1))).collect();
    let mut cols = vec![Column { name: "fecha".into(), data: ColumnData::Datetime(days) }];
    cols.extend(["pib", "consumo", "inversion", "interes"].iter().enumerate().map(|(j, n)| Column::numeric(*n, rows.iter().map(|r| r[j + 2]).collect())));
    cols.push(Column::text("lado", &rows.iter().map(|r| Some(if r[0] < 1984.0 { "antes" } else { "despues" })).collect::<Vec<_>>()));
    Table::new(cols)
}

fn number(r: &AnalysisResult, table: &str, row: usize, col: usize) -> f64 {
    match &r.tables.iter().find(|t| t.id == table).unwrap().rows[row][col] {
        Cell::Num(v) => *v,
        c => panic!("{c:?}"),
    }
}

fn run<P: serde::de::DeserializeOwned>(f: fn(&Table, &P, &RunContext) -> Result<AnalysisResult>, v: serde_json::Value) -> Result<AnalysisResult> {
    f(&table(), &serde_json::from_value(v).unwrap(), &RunContext::default())
}

#[test]
fn regression_tests_in_order() {
    let f = "consumo ~ pib + interes";
    let r = run(regression_tests, json!({ "formula": f, "time": "fecha", "lags": 4, "break_at": "1984-01-01" })).unwrap();
    close(number(&r, "tests", 0, 2), 1.857_732_853, 1e-6);
    close(number(&r, "tests", 1, 2), 14.150_380_134, 1e-6);
    close(number(&r, "tests", 2, 2), 151.777_113_915, 1e-6);
    close(number(&r, "tests", 3, 2), 1.749_233_133, 1e-6);
    // 1984 starts at the hundredth quarter.
    close(number(&r, "tests", 4, 2), 6.295_560_873, 1e-6);
    assert_eq!(r.payload["break"], "1969-10-01");
    assert!(r.assumptions.iter().any(|a| a.key == "variance" && a.action.as_ref().unwrap().params["hc3"] == true));
    let g = run(regression_tests, json!({ "formula": f, "time": "fecha", "group": "lado" })).unwrap();
    close(number(&g, "tests", 4, 2), 6.295_560_873, 1e-6);
    assert_eq!(run(regression_tests, json!({ "formula": f, "time": "fecha", "break_at": "1/1/1984" })).unwrap().tables, r.tables);
    for bad in [json!({ "formula": f, "break_at": "ayer" }), json!({ "formula": f, "break_at": "2" }), json!({ "formula": f, "group": "interes" }), json!({ "formula": f, "lags": 90 }), json!({ "formula": "consumo ~ 0 + pib" }), json!({ "formula": f, "time": "lado" })] {
        assert!(run(regression_tests, bad.clone()).is_err(), "{bad}");
    }
    assert!(run(regression_tests, json!({ "formula": "consumo ~ lado" })).is_ok());
}

#[test]
fn granger_table() {
    // The series are already logarithms, so growth is their difference.
    let r = run(granger, json!({ "time": "fecha", "columns": ["consumo", "pib"], "change": "diff", "lags": 2 })).unwrap();
    close(number(&r, "granger", 1, 2), 0.243_097_615, 1e-6);
    close(number(&r, "granger", 1, 4), 0.784_432_259, 1e-6);
    let r = run(granger, json!({ "time": "fecha", "columns": ["consumo", "pib"], "change": "diff", "lags": 4 })).unwrap();
    close(number(&r, "granger", 1, 2), 1.320_824_977, 1e-6);
    close(number(&r, "granger", 1, 4), 0.263_714_478, 1e-6);
    let r = run(granger, json!({ "time": "fecha", "columns": ["consumo", "pib", "inversion", "interes"] })).unwrap();
    let c = r.assumptions.iter().find(|a| a.key == "stationarity").unwrap();
    assert!(c.status == Status::Violated && c.action.as_ref().unwrap().params["change"] == "log_diff");
    for bad in [json!({ "columns": ["pib"] }), json!({ "columns": ["pib", "pib"] }), json!({ "columns": ["pib", "consumo"], "lags": 0 }), json!({ "columns": ["pib", "consumo"], "lags": 80 })] {
        assert!(run(granger, bad).is_err());
    }
}

#[test]
fn cointegration_and_var() {
    let r = run(cointegration, json!({ "time": "fecha", "columns": ["consumo", "pib"] })).unwrap();
    close(r.payload["p_value"].as_f64().unwrap(), 0.029_407_01, 1e-5);
    assert!(r.equation.starts_with("consumo ="));
    let r = run(cointegration, json!({ "time": "fecha", "columns": ["pib", "consumo", "inversion"], "lags": 1 })).unwrap();
    close(number(&r, "johansen", 0, 2), 28.868_230_656, 1e-5);
    assert!(run(cointegration, json!({ "columns": ["pib", "consumo"], "log": true })).unwrap().equation.starts_with("ln(pib) ="));

    let v = json!({ "time": "fecha", "columns": ["pib", "consumo", "inversion"], "change": "diff", "horizon": 5 });
    let r = run(vector_autoregression, v.clone()).unwrap();
    assert_eq!(r.payload["lags"], 3, "least AIC of statsmodels among 12 lags");
    let mut v2 = v.clone();
    v2["lags"] = json!(2);
    let r = run(vector_autoregression, v2).unwrap();
    close(number(&r, "forecast", 0, 1), 0.005_025_868, 1e-5);
    close(number(&r, "forecast", 0, 2), -0.009_786_280_3, 1e-5);
    // The level adds the forecast change to the last value.
    close(number(&r, "forecast", 0, 4), 9.469_640_18 + 0.005_025_868, 1e-3);
    // Cause: consumption; effect: output.
    close(number(&r, "causality", 2, 2), 16.971_933_172, 1e-6);
    assert_eq!(r.charts.len(), 7);
    assert!(run(vector_autoregression, json!({ "columns": ["pib", "consumo"], "horizon": 0 })).is_err());
    let mut repeated = table();
    let ColumnData::Datetime(d) = &mut repeated.columns[0].data else { panic!() };
    d[3] = d[4];
    assert!(vector_autoregression(&repeated, &serde_json::from_value(v).unwrap(), &RunContext::default()).is_err());
}

#[test]
fn smoothers_and_automatic_choice() {
    let y: Vec<f64> = include_str!("air.csv").lines().map(|l| l.trim().parse().unwrap()).collect();
    let days = (0..144).map(|i| Some(epoch_ms(1949 + i / 12, i % 12 + 1, 1))).collect();
    let t = Table::new(vec![Column { name: "mes".into(), data: ColumnData::Datetime(days) }, Column::numeric("pasajeros", y)]);
    let go = |v: serde_json::Value| smooth(&t, &serde_json::from_value(v).unwrap(), &RunContext::default());
    for m in ["centred", "trailing", "weighted", "exponential", "median", "spencer"] {
        let r = go(json!({ "time": "mes", "value": "pasajeros", "method": m, "window": 5 })).unwrap();
        assert_eq!(r.charts.len(), 2, "{m}");
    }
    let r = go(json!({ "time": "mes", "value": "pasajeros", "window": 12 })).unwrap();
    // First centred average of a year, as published with the series.
    close(number(&r, "values", 0, 2), 126.791_667, 1e-6);
    assert_eq!(r.assumptions[0].status, Status::Ok);
    for bad in [json!({ "value": "pasajeros", "window": 1 }), json!({ "value": "pasajeros", "window": 4, "method": "median" }), json!({ "value": "pasajeros", "alpha": 0.0, "method": "exponential" })] {
        assert!(go(bad).is_err());
    }
    let go = |v: serde_json::Value| forecast(&t, &serde_json::from_value(v).unwrap(), &RunContext::default());
    let r = go(json!({ "time": "mes", "value": "pasajeros", "periods": [12], "horizon": 12 })).unwrap();
    let compared = r.tables.iter().find(|t| t.id == "comparison").unwrap();
    assert!(compared.rows.len() == 13 && compared.strong.len() == 1);
    let r = go(json!({ "time": "mes", "value": "pasajeros", "periods": [12], "holdout": 0 })).unwrap();
    assert_eq!(r.tables.iter().find(|t| t.id == "comparison").unwrap().strong, vec![0]);
    for m in ["mean", "random_walk", "drift", "seasonal_naive", "trend", "moving_average", "exponential", "holt", "holt_winters", "holt_winters_multiplicative"] {
        assert!(go(json!({ "value": "pasajeros", "method": m, "periods": [12] })).is_ok(), "{m}");
    }
    assert!(go(json!({ "value": "pasajeros", "method": "moving_average", "window": 100 })).is_err());
}
