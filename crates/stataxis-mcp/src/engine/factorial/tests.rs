//! The whole study of a factorial experiment, from the design to the report.

use super::design::{DesignFactor, DesignSpec};
use super::*;
use serde_json::json;
use stataxis_core::{Cell, ChartData, ResultTable};

fn run(e: &Engine, kind: &str, params: Value, dataset: Option<&str>, filter: Option<&str>) -> Result<Arc<ResultRecord>> {
    let request = RunRequest { kind: kind.into(), params, dataset_id: dataset.map(Into::into), filter: filter.map(Into::into), seed: None, job_id: None, replace: None };
    e.run(request, Origin::Gui, CancellationToken::new())
}

fn table<'a>(r: &'a ResultRecord, id: &str) -> &'a ResultTable {
    r.result.tables.iter().find(|t| t.id == id).unwrap_or_else(|| panic!("{} has no table {id}", r.kind))
}

fn chart<'a>(r: &'a ResultRecord, id: &str) -> &'a ChartData {
    &r.result.charts.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("{} has no chart {id}", r.kind)).data
}

fn text(c: &Cell) -> String {
    match c {
        Cell::Text(s) => render(s, Lang::Es).into_owned(),
        c => panic!("{c:?} is not a text"),
    }
}

const FACTORS: [&str; 5] = ["moneda", "mano", "angulo", "alumno", "altura"];

#[test]
fn factorial_experiment_from_end_to_end() {
    let e = Engine::new().unwrap();
    // 1. Design with several random orders, checked and sorted.
    let levels: [&[&str]; 5] = [&["2 €", "20 c", "2 c"], &["derecha", "izquierda"], &["0", "45"], &["al_1", "al_2"], &["20 cm", "brazo_H", "brazo_V"]];
    let spec = DesignSpec {
        factors: FACTORS.iter().zip(levels).map(|(n, l)| DesignFactor { name: (*n).into(), levels: l.iter().map(|l| (*l).into()).collect() }).collect(),
        layout: Default::default(),
        replicates: 1,
        orders: 8,
        seed: 11,
        response: Some("distancia".into()),
        sort_by: None,
        order_name: "orden".into(),
    };
    let preview = e.preview_design(&spec).unwrap();
    assert_eq!(preview.runs, 72);
    let design = e.create_design(&spec, None).unwrap();
    let balance = run(&e, "models.balance", json!({ "orders": preview.orders, "factors": FACTORS }), Some(&design.id), None).unwrap();
    // The dialog and the analysis agree.
    for (i, row) in table(&balance, "balance").rows.iter().take(5).enumerate() {
        for (k, p) in preview.p_values.iter().enumerate() {
            assert!((row[k + 1].as_f64().unwrap() - p[i]).abs() < 1e-12);
        }
    }

    let d = e.load(DataSource::Sample { name: "experimento_monedas".into(), seed: None }, None, vec![]).unwrap();
    let id = Some(d.id.as_str());
    let go = |kind: &str, params: Value| run(&e, kind, params, id, None).unwrap();

    // 2. Chosen statistics.
    let r = go("stats.describe", json!({ "columns": ["distancia"], "statistics": ["min", "max", "range", "iqr", "mean", "median", "variance", "std", "std_skewness", "std_kurtosis"], "bins": 9 }));
    assert_eq!(table(&r, "statistics").rows.len(), 10);
    // 3. Histogram with the chosen bins, box plot and probability paper.
    let ChartData::Histogram { counts, .. } = r.result.charts.iter().find_map(|c| matches!(c.data, ChartData::Histogram { .. }).then_some(&c.data)).unwrap() else { panic!() };
    assert_eq!((counts.len(), counts.iter().sum::<f64>()), (9, 72.0));
    assert!(r.result.charts.iter().any(|c| matches!(c.data, ChartData::Box { .. })));
    let r = go("stats.normality", json!({ "column": "distancia" }));
    assert!(r.result.charts.iter().any(|c| !c.y_ticks.is_empty()));
    // 4. Every family, ordered by likelihood, with the best five over the histogram.
    let r = go("stats.fit_distribution", json!({ "column": "distancia", "bins": 9 }));
    assert!(r.result.tables[0].rows.len() >= 15);
    let ChartData::Histogram { counts, lines, .. } = r.result.charts.iter().find_map(|c| matches!(c.data, ChartData::Histogram { .. }).then_some(&c.data)).unwrap() else { panic!() };
    assert_eq!((counts.len(), lines.len()), (9, 5));
    // 5. Intervals with their formulas.
    let r = go("stats.intervals", json!({ "column": "distancia", "confidence": 0.95 }));
    assert!(table(&r, "working").rows.iter().any(|w| text(&w[3]).contains("t(0,025; 71)")));
    // 6. Calculator, without any table.
    let r = run(&e, "stats.distribution", json!({ "distribution": { "family": "f", "df1": 2, "df2": 60 }, "values": [3.15, 4.98], "probabilities": [0.95, 0.99] }), None, None).unwrap();
    assert!((r.result.tables[1].rows[0][2].as_f64().unwrap() - 3.1504).abs() < 1e-4);

    // 7. Full model up to double interactions.
    let anova = json!({ "response": "distancia", "factors": FACTORS, "order": 2, "id": "orden" });
    let full = go("models.anova", anova.clone());
    assert_eq!(table(&full, "anova").rows.len(), 5 + 10 + 2);
    let counted = table(&full, "p_ranges").rows[3][4].as_f64().unwrap();
    assert_eq!(counted as usize, table(&full, "anova").rows.iter().filter(|r| r[5].as_f64().is_some_and(|p| p < 0.10)).count());
    let without = go("models.anova", json!({ "response": "distancia", "factors": FACTORS, "order": 3, "excluded": ["alumno"] }));
    assert_eq!(table(&without, "anova").rows.len(), 4 + 6 + 4 + 2);
    // 10. The two failed throws stand out and can be left out at once.
    let out: Vec<&Value> = full.result.payload["anomalies"].as_array().unwrap().iter().filter(|a| a["severe"] == true).collect();
    let mut labels: Vec<&str> = out.iter().map(|a| a["label"].as_str().unwrap()).collect();
    labels.sort_unstable();
    assert_eq!(labels, ["orden 27", "orden 54"]);
    let action = full.result.assumptions.iter().find(|a| a.key == "anomalies").and_then(|a| a.action.clone()).unwrap();
    let filter = action.filter.unwrap();
    // 8. Simplification without them.
    let mut simple = anova.clone();
    simple["simplify"] = true.into();
    let clean = run(&e, "models.anova", simple.clone(), id, Some(&filter)).unwrap();
    assert_eq!(clean.selected, Some([70, 72]));
    assert_eq!(clean.result.payload["terms"], json!(["moneda", "mano", "angulo", "altura", "angulo:altura"]));
    assert!(!table(&clean, "steps").rows.is_empty());
    assert!(clean.result.metric("sigma") < full.result.metric("sigma"));
    assert!(clean.result.metric("residual_normality").unwrap() > 0.05);
    // Values from statsmodels and SciPy for the same rows.
    let near = |a: Option<f64>, b: f64| assert!((a.unwrap() - b).abs() < 1e-8 * (1.0 + b.abs()), "{a:?} vs {b}");
    for (row, (ss, f)) in table(&clean, "anova").rows.iter().zip([(2.77986548, 45.41548994), (1.76331571, 57.61562764), (3.71499182, 121.38585478), (13.16798048, 215.12921757), (2.22092918, 36.28398125)]) {
        near(row[1].as_f64(), ss);
        near(row[4].as_f64(), f);
    }
    near(clean.result.metric("sigma"), 0.1749423235);
    near(clean.result.metric("r2"), 0.9285954297);
    assert!((clean.result.metric("residual_normality").unwrap() - 0.8355470132).abs() < 1e-3);
    // 9. Means of the interaction, with both arrangements and other methods.
    let ChartData::Means { categories, series, .. } = chart(&clean, "means:angulo:altura") else { panic!() };
    assert_eq!((categories.len(), series.len()), (2, 3));
    let mut other = simple.clone();
    other["swapped"] = json!(["angulo:altura"]);
    other["comparison"] = "tukey".into();
    let tukey = run(&e, "models.anova", other, id, Some(&filter)).unwrap();
    let ChartData::Means { categories, series: wide, .. } = chart(&tukey, "means:angulo:altura") else { panic!() };
    assert_eq!((categories.len(), wide.len()), (3, 2));
    assert!(wide[0].high[0] - wide[0].low[0] > series[0].high[0] - series[0].low[0]);
    // 10. Transformations: the response is multiplicative, so the logarithm is accepted.
    let r = go("models.transformations", anova.clone());
    assert_eq!(table(&r, "p_values").columns.len(), 6);
    let mut log = simple.clone();
    log["transform"] = "log".into();
    let logged = run(&e, "models.anova", log, id, Some(&filter)).unwrap();
    // Predictions come back in metres.
    let metres = logged.result.metric("optimum").unwrap();
    assert!((metres / clean.result.metric("optimum").unwrap() - 1.0).abs() < 0.05);
    // 11. Equal variances.
    assert_eq!(table(&clean, "variance_ratios").rows.len(), 5);
    let ratio = &table(&clean, "variance_ratios").rows[0];
    assert!(ratio[5].as_f64() > ratio[4].as_f64());
    assert!(table(&clean, "squared_residuals").rows.len() > 5);
    assert!(clean.result.charts.iter().any(|c| c.id == "resid_box:altura"));
    // 12. Best conditions: right hand, 45 degrees and horizontal arm.
    let best = &clean.result.payload["optimum"];
    let level = |f: &str| best["levels"].as_array().unwrap().iter().find(|l| l["factor"] == f).unwrap()["levels"].clone();
    assert_eq!((level("mano"), level("angulo"), level("altura")), (json!(["derecha"]), json!(["45"]), json!(["brazo_H"])));
    assert_eq!(level("alumno"), json!(["al_1", "al_2"]));
    assert_eq!(level("moneda"), json!(["2 €", "20 c"]));
    assert_eq!(best["runs"], 4);
    let limits = table(&clean, "optimum_interval");
    let sigma = clean.result.metric("sigma").unwrap();
    for (row, limits) in limits.rows.iter().zip([[3.5128511905, 3.1699642364, 3.8557381445], [3.5128511905, 3.1451772406, 3.8805251404]]) {
        near(row[2].as_f64(), limits[0]);
        near(row[4].as_f64(), limits[1]);
        near(row[5].as_f64(), limits[2]);
    }
    near(table(&clean, "variance_ratios").rows[4][6].as_f64(), 0.641001741837815);
    // 13. Half of the data for each coin angle.
    let mut halves = simple.clone();
    halves["split"] = "angulo".into();
    let r = run(&e, "models.anova_halves", halves, id, Some(&filter)).unwrap();
    assert_eq!(table(&r, "p_values").rows.len(), 4 + 6);
    assert!(text(&table(&r, "optimum").rows[3][2]).contains("brazo_H"));
    let mut wrong = anova.clone();
    wrong["split"] = "altura".into();
    assert!(run(&e, "models.anova_halves", wrong, id, None).is_err());
    // 14. Regression with selection of terms.
    let r = go("stats.correlation", json!({ "columns": ["distancia", "angulo", "orden"] }));
    assert!((r.result.metric("critical_r").unwrap() - 0.2319).abs() < 1e-4);
    let chosen = run(&e, "models.selection", json!({ "formula": "distancia ~ moneda + mano + angulo*altura + alumno + orden + I(orden^2)", "direction": "backward" }), id, Some(&filter)).unwrap();
    assert!(chosen.result.subtitle.contains("angulo:altura") && !chosen.result.subtitle.contains("alumno"));
    assert!(render(&chosen.result.equation, Lang::Es).starts_with("distancia = "));
    // 15. Both models side by side. They have the same effects, so they agree.
    let same = run(&e, "models.regression", json!({ "formula": "distancia ~ moneda + mano + angulo*altura" }), id, Some(&filter)).unwrap();
    let r = run(&e, "models.compare", json!({ "results": [clean.id, same.id, full.id] }), None, None).unwrap();
    let rows = &table(&r, "comparison").rows;
    for k in 6..11 {
        assert!((rows[0][k].as_f64().unwrap() - rows[1][k].as_f64().unwrap()).abs() < 1e-8, "column {k}");
    }
    assert!((rows[0][8].as_f64().unwrap() - sigma).abs() < 1e-9);
    assert!(run(&e, "models.compare", json!({ "results": [clean.id, balance.id] }), None, None).is_err());

    // Residuals and predictions go back to the table, empty in the excluded runs.
    let saved = e.save_columns(&clean.id, &["residuals".into(), "fitted".into()]).unwrap();
    assert_eq!(saved.columns.len(), 9);
    assert_eq!(e.rows(&d.id, 0, 72).unwrap().iter().filter(|r| r[7].is_null()).count(), 2);
    // The report draws every chart, and all the text has a translation.
    let doc = e.document(&[clean.id.clone(), chosen.id.clone(), r.id.clone()], None).unwrap();
    for lang in [Lang::Es, Lang::En] {
        let html = stataxis_core::i18n::with(lang, || stataxis_report::render(&doc, stataxis_report::Format::Html).map(|b| String::from_utf8(b).unwrap())).unwrap();
        assert!(html.matches("<svg").count() > 15 && html.contains("distancia = "));
    }
}
