//! Complete analyses of survival against the R package `survival` 3.x with the
//! synthetic tables `survival.csv` and `lives.csv`, and what they say when the
//! data cannot answer.

use serde_json::{json, Value};
use stataxis_core::{AnalysisResult, Cell, Column, ColumnData, ResultTable, RunContext, Status, Table};
use stataxis_models::survival::aft::{turnbull, Life};
use stataxis_models::survival::aft_analysis::{self, life_regression};
use stataxis_models::survival::cox_analysis::{self, cox};

fn read(text: &str) -> Table {
    let mut lines = text.lines().map(|l| l.split(',').collect::<Vec<_>>());
    let head = lines.next().unwrap();
    let rows: Vec<Vec<&str>> = lines.collect();
    Table::new(
        head.iter()
            .enumerate()
            .map(|(k, name)| {
                let v: Vec<Option<&str>> = rows.iter().map(|r| Some(r[k]).filter(|s| !s.is_empty())).collect();
                if v.iter().flatten().all(|s| s.parse::<f64>().is_ok()) { Column::numeric(*name, v.iter().map(|s| s.map_or(f64::NAN, |s| s.parse().unwrap())).collect()) } else { Column::text(*name, &v) }
            })
            .collect(),
    )
}
fn survival() -> Table {
    read(include_str!("survival.csv"))
}
fn run_cox(t: &Table, p: Value) -> stataxis_core::Result<AnalysisResult> {
    cox(t, &serde_json::from_value(p).unwrap(), &RunContext::default())
}
fn run_life(t: &Table, p: Value) -> stataxis_core::Result<AnalysisResult> {
    life_regression(t, &serde_json::from_value(p).unwrap(), &RunContext::default())
}
fn table<'a>(r: &'a AnalysisResult, id: &str) -> &'a ResultTable {
    r.tables.iter().find(|t| t.id == id).unwrap_or_else(|| panic!("{id}"))
}
fn number(c: &Cell) -> f64 {
    serde_json::to_value(c).unwrap().as_f64().unwrap_or(f64::NAN)
}
fn row(t: &ResultTable, k: usize, from: usize) -> Vec<f64> {
    t.rows[k][from..].iter().map(number).collect()
}
fn column(t: &ResultTable, k: usize) -> Vec<f64> {
    t.rows.iter().map(|r| number(&r[k])).collect()
}
fn metric(r: &AnalysisResult, key: &str) -> f64 {
    serde_json::to_value(r.metrics.iter().find(|m| m.key == key).unwrap()).unwrap()["value"].as_f64().unwrap()
}
fn status(r: &AnalysisResult, key: &str) -> Option<Status> {
    r.assumptions.iter().find(|a| a.key == key).map(|a| a.status)
}
fn all(a: &[f64], b: &[f64], tol: f64) {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).for_each(|(x, y)| assert!((x - y).abs() <= tol * y.abs().max(1.0), "{a:?} != {b:?}"));
}

const COX: &str = r#"{"time":"tiempo","status":"estado","failed":"1","covariates":["edad","trat","marca"]}"#;
fn with(base: &str, more: Value) -> Value {
    let mut v: Value = serde_json::from_str(base).unwrap();
    v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    v
}

#[test]
fn cox_tables() {
    let r = run_cox(&survival(), with(COX, json!({ "profiles": [{ "name": "uno", "values": { "edad": 70, "trat": "C", "marca": 1 } }, { "name": "dos" }], "times": [5, 12] }))).unwrap();
    // summary(coxph(Surv(tiempo, estado) ~ edad + trat + marca)) and drop1.
    let c = table(&r, "coefficients");
    let hr: Vec<f64> = (0..4).flat_map(|k| row(c, k, 5)).collect();
    all(&hr, &[1.06175540313, 1.03089552287, 1.09353907459, 0.55420146036, 0.28307143704, 1.08502384374, 0.77662138373, 0.41540672661, 1.45192827906, 1.62698635801, 1.21142113144, 2.18510684721], 1e-8);
    all(&column(table(&r, "tests"), 1), &[26.791825731, 24.54, 26.058615805], 1e-3);
    all(&column(table(&r, "terms"), 1), &[16.477509098, 3.028500792, 10.492757261], 1e-8);
    all(&[metric(&r, "concordance"), metric(&r, "aic")], &[0.702766531714, 429.972710792], 1e-9);
    // survfit with conf.type = "log-log" and the relative risk of the profile.
    let p = table(&r, "profiles");
    all(&row(p, 0, 2), &[2.2530282711, 1.0549961863, 4.8115210804, 4.0, 3.0, 7.0], 1e-8);
    all(&row(p, 1, 2), &[1.0, 1.0, 1.0, 9.0, 5.0, 12.0], 1e-8);
    let s = table(&r, "survival_at");
    all(&column(s, 2), &[0.366589036473, 0.072051737072, 0.640563716376, 0.311149306277], 1e-8);
    all(&column(s, 3), &[0.168067568094, 0.010205648842, 0.467857977242, 0.145672752474], 1e-7);
    all(&column(s, 4), &[0.56854337742, 0.22111331688, 0.77014505169, 0.49285120838], 1e-7);
    // residuals(type = "dfbetas") with the sign of what happens without the row.
    let i = table(&r, "influential");
    assert_eq!(serde_json::to_value(&i.rows[0][0]).unwrap(), "3");
    all(&row(i, 0, 4)[..1], &[0.34336739881], 1e-8);
    all(&row(i, 0, 6), &[0.4487694027], 1e-8);
}

#[test]
fn cox_columns_for_the_table() {
    let (rows, c) = cox_analysis::fitted(&survival(), &serde_json::from_str(COX).unwrap(), &RunContext::default()).unwrap();
    assert_eq!((rows.len(), c.len()), (90, 5));
    all(&c[0][..6], &[-0.082008165971, -0.407181595879, 0.771741070061, 0.371121296083, -0.581845620058, 0.286926567434], 1e-8);
    all(&c[1][..1], &[(-0.082008165971f64).exp()], 1e-8);
    all(&c[2][..6], &[0.34100548266, 0.91692237129, -1.80181955042, 0.63943057423, -0.1474189026, 0.66854574988], 1e-8);
    all(&c[3][..6], &[0.38996046344, 1.77260116852, -1.24221616867, 0.87251382188, -0.14074029459, 0.93350922619], 1e-8);
    all(&c[4][2..3], &[0.34336739881], 1e-8);
}

#[test]
fn cox_with_strata_and_another_reference() {
    // An interaction with the stratum: only its product with age is left.
    let r = run_cox(&survival(), with(COX, json!({ "covariates": ["edad", "marca"], "strata": ["trat"], "interactions": ["edad:trat"] }))).unwrap();
    all(&column(table(&r, "coefficients"), 1), &[0.067577336986, 0.433882360841, -0.018679957534, -0.010677975899], 1e-8);
    all(&[metric(&r, "likelihood_ratio")], &[2.0 * (158.445622142753 - 148.614768220945)], 1e-8);
    let r = run_cox(&survival(), with(COX, json!({ "references": { "trat": "C" } }))).unwrap();
    all(&column(table(&r, "coefficients"), 1), &[0.059923579091, 0.252802326999, -0.337424684475, 0.486729443454], 1e-8);
    // The offers for a hazard that is not proportional can be run.
    for (a, p) in r.assumptions.iter().filter_map(|a| a.action.as_ref().map(|q| (a, &q.params))) {
        let mut next = with(COX, json!({}));
        next.as_object_mut().unwrap().extend(p.as_object().unwrap().clone());
        assert!(run_cox(&survival(), next).is_ok(), "{}", a.key);
    }
}

#[test]
fn cox_says_when_the_data_are_not_enough() {
    // Nobody treated has the event.
    let n = 24;
    let arm: Vec<Option<&str>> = (0..n).map(|i| Some(if i % 2 == 0 { "no" } else { "si" })).collect();
    let state: Vec<f64> = (0..n).map(|i| f64::from(u8::from(i % 2 == 0))).collect();
    let time: Vec<f64> = (0..n).map(|i| f64::from(i + 1)).collect();
    let age: Vec<f64> = (0..n).map(|i| f64::from((i * 7) % 11)).collect();
    let t = Table::new(vec![Column::numeric("t", time), Column::numeric("e", state), Column::text("arm", &arm), Column::numeric("age", age.clone()), Column::numeric("twice", age.iter().map(|v| 2.0 * v).collect())]);
    let r = run_cox(&t, json!({ "time": "t", "status": "e", "failed": "1", "covariates": ["arm", "age", "twice"] })).unwrap();
    assert_eq!(status(&r, "separation"), Some(Status::Violated));
    assert_eq!(status(&r, "aliased"), Some(Status::Warn));
    assert_ne!(status(&r, "events_per_variable"), Some(Status::Ok));
    let c = table(&r, "coefficients");
    assert_eq!(serde_json::to_value(&c.rows[0][1]).unwrap(), "−∞");
    assert!(number(&c.rows[1][1]).is_finite());
    for p in [
        json!({ "time": "t", "status": "e", "failed": "1", "covariates": [] }),
        json!({ "time": "t", "status": "e", "failed": "7", "covariates": ["age"] }),
        json!({ "time": "t", "status": "e", "failed": "1", "covariates": ["t"] }),
        json!({ "time": "arm", "covariates": ["age"] }),
        json!({ "time": "t", "covariates": ["age"], "confidence": 1.5 }),
        json!({ "time": "t", "covariates": ["age"], "profiles": [{ "name": "x", "values": { "arm": "si" } }] }),
    ] {
        assert!(run_cox(&t, p.clone()).is_err(), "{p}");
    }
}

/// Every subject cut at time 4 in two rows.
fn halves(t: &Table) -> Table {
    let (time, state) = (t.numeric("tiempo").unwrap(), t.numeric("estado").unwrap());
    let rows: Vec<(usize, bool)> = (0..t.n_rows()).flat_map(|i| if time[i] > 4.0 { vec![(i, false), (i, true)] } else { vec![(i, true)] }).collect();
    let of = |f: &dyn Fn(usize, bool) -> f64| rows.iter().map(|(i, last)| f(*i, *last)).collect::<Vec<_>>();
    let ColumnData::Categorical { codes, levels } = &t.column("trat").unwrap().data else { panic!() };
    Table::new(vec![
        Column::numeric("id", of(&|i, _| i as f64)),
        Column::numeric("inicio", of(&|i, last| if last && time[i] > 4.0 { 4.0 } else { 0.0 })),
        Column::numeric("tiempo", of(&|i, last| if last { time[i] } else { 4.0 })),
        Column::numeric("estado", of(&|i, last| if last { state[i] } else { 0.0 })),
        Column::numeric("edad", of(&|i, _| t.numeric("edad").unwrap()[i])),
        Column::text("trat", &rows.iter().map(|(i, _)| Some(&levels[codes[*i] as usize])).collect::<Vec<_>>()),
        Column::numeric("marca", of(&|i, _| t.numeric("marca").unwrap()[i])),
    ])
}

#[test]
fn cox_does_not_depend_on_how_the_rows_are_cut() {
    let t = survival();
    let cut = halves(&t);
    let whole = run_cox(&t, with(COX, json!({ "robust": true, "time_varying": ["trat"] }))).unwrap();
    let parts = run_cox(&cut, with(COX, json!({ "entry": "inicio", "id": "id", "robust": true, "time_varying": ["trat"] }))).unwrap();
    for k in 0..6 {
        all(&row(table(&parts, "coefficients"), k, 1), &row(table(&whole, "coefficients"), k, 1), 1e-7);
    }
    all(&[metric(&parts, "concordance"), metric(&parts, "aic")], &[metric(&whole, "concordance"), metric(&whole, "aic")], 1e-9);
    assert_eq!(metric(&parts, "subjects"), 90.0);
    assert!(metric(&parts, "rows") > 90.0);
    assert!(table(&parts, "changing").rows.len() > 1);
    assert!(parts.charts.iter().any(|c| c.id.starts_with("changing")));
    // Without the entry the rows of a subject share the time.
    assert_eq!(status(&run_cox(&cut, with(COX, json!({ "id": "id" }))).unwrap(), "repeated"), Some(Status::Warn));
    assert_eq!(status(&parts, "repeated"), None);
    assert!(run_cox(&t, with(COX, json!({ "id": "id", "entry": "inicio" }))).is_err());
}

const LIFE: &str = r#"{"time":"tiempo","status":"estado","failed":"1","covariates":["edad","trat","marca"]}"#;

#[test]
fn life_tables() {
    let r = run_life(&survival(), with(LIFE, json!({}))).unwrap();
    // survreg(Surv(tiempo, estado) ~ edad + trat + marca) and drop1.
    all(&[metric(&r, "likelihood_ratio"), metric(&r, "aic")], &[27.538402321, 421.43408591], 1e-8);
    all(&column(table(&r, "terms"), 1), &[17.8191057598, 2.5122441929, 10.2789756145], 1e-7);
    all(&row(table(&r, "factors"), 2, 1), &[1.2154465199, 0.7991008584, 1.8487156247, 0.74890497404, 0.40173176159, 1.39610235923], 1e-7);
    // Sorted by AIC.
    all(&column(table(&r, "distributions"), 3), &[415.66003593, 418.43251093, 421.43408591, 432.00935526], 1e-7);
    let offer = r.assumptions.iter().find(|a| a.key == "distribution").and_then(|a| a.action.as_ref()).unwrap();
    assert_eq!(offer.params["distribution"], "lognormal");
    let (rows, c) = aft_analysis::fitted(&survival(), &serde_json::from_str(LIFE).unwrap(), &RunContext::default()).unwrap();
    assert_eq!(rows.len(), 90);
    all(&c[0][..5], &[9.4776631621, 12.1604468646, 5.3623666295, 6.6878827905, 13.5151800151], 1e-7);
    all(&c[1][..5], &[-0.44314868799, -2.44059831359, 1.15787490653, -1.1282334959, 0.28659041384], 1e-7);
    all(&c[2][..5], &[0.642011740558, 0.087108717538, 3.18316156755, 0.32360440031, 1.331878582703], 1e-7);
}

#[test]
fn life_with_accelerated_stress() {
    let r = run_life(&survival(), with(LIFE, json!({ "covariates": ["edad", "id"], "changes": { "edad": "arrhenius_celsius", "id": "inverse_power" }, "percentiles": [10, 50], "times": [5], "profiles": [{ "name": "uso", "values": { "edad": 20, "id": 40 } }, { "name": "ensayo", "values": { "edad": 60, "id": 40 } }] }))).unwrap();
    // survreg with 1/(8.617333262e-5·(edad + 273.15)) and log(id).
    let c = table(&r, "coefficients");
    all(&column(c, 1)[..3], &[-8.915526590658, 0.332340919997, -0.013890983826], 1e-7);
    all(&column(c, 2)[..3], &[3.2110148848815, 0.0952635100776, 0.1041149181255], 1e-6);
    let q = table(&r, "percentiles");
    let limit = |m: f64, e: f64| [m.exp(), (m - 1.959963984540054 * e).exp(), (m + 1.959963984540054 * e).exp()];
    all(&row(q, 0, 3), &limit(2.57953457642, 0.457286852537), 1e-6);
    all(&row(q, 1, 3), &limit(3.92699121958, 0.449066323233), 1e-6);
    let physical = table(&r, "physical");
    all(&column(physical, 2), &[0.332340919997, 0.013890983826], 1e-7);
    // The factor between two temperatures is that of Arrhenius' equation.
    let k = 8.617333262e-5;
    all(&row(table(&r, "acceleration"), 0, 2)[..1], &[(0.332340919997 / k * (1.0 / 293.15 - 1.0 / 333.15f64)).exp()], 1e-7);
    assert_eq!(status(&r, "extrapolation"), Some(Status::Warn));
}

#[test]
fn life_with_intervals() {
    let t = read(include_str!("lives.csv"));
    let r = run_life(&t, json!({ "time": "desde", "upper": "hasta", "covariates": ["edad", "trat", "marca"] })).unwrap();
    assert!(r.charts.iter().any(|c| c.id == "probability"));
    assert_eq!(metric(&r, "n"), 90.0);
    assert!(aft_analysis::fitted(&t, &serde_json::from_value(json!({ "time": "desde", "upper": "hasta", "covariates": ["edad"] })).unwrap(), &RunContext::default()).unwrap().1.iter().flatten().all(|v| v.is_finite()));
    // Turnbull's curve: maximum of the likelihood found apart with an EM over
    // every point of the axis in Python; `survfit` stops within 0,001 of it.
    let (a, b) = (t.numeric("desde").unwrap(), t.numeric("hasta").unwrap());
    let lives: Vec<Life> = a.iter().zip(b).map(|(a, b)| match (a.is_finite(), b.is_finite()) { (false, _) => Life::Left(*b), (_, false) => Life::Right(*a), _ if a == b => Life::Exact(*a), _ => Life::Interval(*a, *b) }).collect();
    let points = turnbull(&lives, 1_000_000).unwrap();
    for (at, before, after) in [(1.0, 1.0, 0.937872), (4.0, 0.785754, 0.683071), (5.0, 0.683071, 0.615178), (5.5, 0.615178, 0.589315), (6.5, 0.589315, 0.544802), (9.0, 0.544802, 0.509509), (17.0, 0.341086, 0.311439)] {
        let p = points.iter().find(|p| p.0 == at).unwrap_or_else(|| panic!("{at} {points:?}"));
        all(&[p.1], &[1.0 - f64::midpoint(before, after)], 1e-4);
    }
}

#[test]
fn life_says_when_the_data_are_not_enough() {
    let state: Vec<Option<&str>> = (0..30).map(|i| Some(["fallo", "fallo", "retirada", "antes"][i % 4])).collect();
    let time: Vec<f64> = (0..30).map(|i| f64::from((i * 13) % 29 + 1)).collect();
    let x: Vec<f64> = (0..30).map(|i| f64::from(i % 3)).collect();
    let t = Table::new(vec![Column::numeric("t", time), Column::text("e", &state), Column::numeric("x", x), Column::numeric("bad", (0..30).map(|i| f64::from(i) - 3.0).collect())]);
    let p = json!({ "time": "t", "status": "e", "failed": "fallo", "left": "antes", "covariates": ["x"], "distribution": "exponential" });
    let r = run_life(&t, p).unwrap();
    assert_eq!(metric(&r, "failures"), 23.0);
    assert!(status(&r, "constant_hazard").is_some());
    for p in [
        json!({ "time": "t", "status": "e", "failed": "fallo", "covariates": [] }),
        json!({ "time": "t", "status": "e", "failed": "fallo", "left": "fallo", "covariates": ["x"] }),
        json!({ "time": "bad", "covariates": ["x"] }),
        json!({ "time": "t", "upper": "x", "covariates": ["bad"] }),
        json!({ "time": "t", "covariates": ["x"], "changes": { "x": "inverse_power" } }),
        json!({ "time": "t", "covariates": ["x"], "percentiles": [100] }),
    ] {
        assert!(run_life(&t, p.clone()).is_err(), "{p}");
    }
}
