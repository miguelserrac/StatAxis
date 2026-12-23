use super::*;
use serde_json::json;
use stataxis_io::edit::TableEdit;

fn edits(v: Value) -> Vec<TableEdit> {
    serde_json::from_value(v).unwrap()
}

fn table(e: &Engine, text: &str) -> DatasetInfo {
    e.create_table(None, None, stataxis_io::edit::parse_clipboard(text), false).unwrap()
}

fn describe(e: &Engine, d: &str, column: &str, filter: Option<&str>) -> Result<Arc<ResultRecord>> {
    let r = RunRequest { kind: "stats.describe".into(), params: json!({ "columns": [column] }), dataset_id: Some(d.into()), filter: filter.map(Into::into), ..Default::default() };
    e.run(r, Origin::Gui, CancellationToken::new())
}

fn stale(e: &Engine, id: &str) -> bool {
    e.results().iter().find(|r| r.id == id).unwrap().stale
}

#[test]
fn a_blank_table_can_be_typed_undone_and_done_again() {
    let e = Engine::new().unwrap();
    let d = e.create_table(None, Some(2), vec![], false).unwrap();
    assert_eq!((d.rows, d.columns.len(), d.name.as_str()), (0, 2, "Tabla 1"));
    e.edit_table(&d.id, &edits(json!([{"op":"write","row":0,"column":0,"cells":[["1","a"],["2","b"]]}]))).unwrap();
    let two = e.edit_table(&d.id, &edits(json!([{"op":"delete_rows","rows":[0]}, {"op":"rename_column","from":"Col_1","to":"peso"}]))).unwrap();
    assert_eq!((two.rows, two.undo, two.redo), (1, 2, 0));
    let u = e.undo(&d.id).unwrap();
    assert_eq!((u.rows, u.undo, u.redo, u.columns[0].name.as_str()), (2, 1, 1, "Col_1"));
    assert_eq!(e.redo(&d.id).unwrap().columns[0].name, "peso");
    e.undo(&d.id).unwrap();
    e.undo(&d.id).unwrap();
    assert!(e.undo(&d.id).is_err());
    // A change after going back discards what could be done again.
    let w = e.edit_table(&d.id, &edits(json!([{"op":"write","row":0,"column":0,"cells":[["5"]]}]))).unwrap();
    assert_eq!((w.rows, w.undo, w.redo), (1, 1, 0));
    // Nothing changes when one of the edits fails.
    assert!(e.edit_table(&d.id, &edits(json!([{"op":"delete_rows","rows":[0]}, {"op":"rename_column","from":"zz","to":"b"}]))).is_err());
    assert_eq!(e.dataset(&d.id).unwrap().rows, 1);
}

#[test]
fn editing_imported_data_leaves_the_file_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.csv");
    std::fs::write(&path, "x,g\n1,a\n2,b\n3,a\n").unwrap();
    let e = Engine::new().unwrap();
    let source = DataSource::Csv { path: path.to_string_lossy().into(), delimiter: None, has_header: true };
    let d = e.load(source.clone(), None, vec![]).unwrap();
    e.set_recipe(&d.id, vec![TransformStep::Derive { name: "doble".into(), expression: "x * 2".into() }]).unwrap();
    let t = e.edit_table(&d.id, &edits(json!([{"op":"write","row":0,"column":0,"cells":[["10"]]}, {"op":"rename_column","from":"x","to":"peso neto"}]))).unwrap();
    assert_eq!(t.calculated, ["doble"]);
    assert_eq!(e.rows(&d.id, 0, 1).unwrap()[0], json!([10.0, "a", 20.0]).as_array().unwrap().clone());
    assert!(e.edit_table(&d.id, &edits(json!([{"op":"write","row":0,"column":2,"cells":[["1"]]}]))).is_err(), "a calculated column is not typed");
    assert!(e.edit_table(&d.id, &edits(json!([{"op":"delete_columns","columns":["peso neto"]}]))).is_err(), "it is used by a formula");
    // A new column goes after the typed ones and the calculated one follows them.
    let t = e.edit_table(&d.id, &edits(json!([{"op":"write","row":0,"column":3,"cells":[["7"]]}]))).unwrap();
    assert_eq!(t.columns.len(), 4);
    let t = e.freeze_column(&d.id, "doble").unwrap();
    assert!(t.calculated.is_empty());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "x,g\n1,a\n2,b\n3,a\n");
    assert_eq!(e.entry(&d.id).unwrap().source, DataSource::Table { from: Some(Box::new(source)) });
    for _ in 0..t.undo {
        e.undo(&d.id).unwrap();
    }
    assert_eq!(e.rows(&d.id, 0, 1).unwrap()[0][0], json!(1.0));
}

#[test]
fn results_know_when_their_data_change() {
    let e = Engine::new().unwrap();
    let d = table(&e, "x\ty\n1\t5\n2\t6\n3\t9\n4\t7");
    let rx = describe(&e, &d.id, "x", None).unwrap();
    let ry = describe(&e, &d.id, "y", Some("x<>4")).unwrap();
    assert_eq!(ry.selected, Some([3, 4]));
    assert!(!stale(&e, &rx.id) && !stale(&e, &ry.id));
    e.edit_table(&d.id, &edits(json!([{"op":"write","row":0,"column":0,"cells":[["100"]]}]))).unwrap();
    assert!(stale(&e, &rx.id));
    assert!(stale(&e, &ry.id), "the filter reads that column");
    e.set_project(ProjectState { report: vec![ReportBlock::Result { id: "b".into(), result_id: rx.id.clone(), comment: String::new(), parts: Default::default() }], ..Default::default() });
    let again = e.rerun(&rx.id, None, CancellationToken::new()).unwrap();
    assert_eq!((again.id.as_str(), e.results().len(), e.results()[0].id.as_str()), (rx.id.as_str(), 2, rx.id.as_str()));
    assert!(!stale(&e, &rx.id));
    assert_ne!(serde_json::to_string(&again.result).unwrap(), serde_json::to_string(&rx.result).unwrap());
    // Going back to the first data makes the other result valid again.
    e.undo(&d.id).unwrap();
    assert!(stale(&e, &rx.id) && !stale(&e, &ry.id));
    assert!(describe(&e, &d.id, "y", Some("x > 1000")).is_err());
    assert!(describe(&e, &d.id, "y", Some("zz > 1")).is_err());
}

#[test]
fn the_project_file_keeps_the_tables() {
    let e = Engine::new().unwrap();
    let d = table(&e, "x\tg\n1,5\ta\n2\t\n");
    let r = describe(&e, &d.id, "x", None).unwrap();
    e.set_project(ProjectState { report: vec![ReportBlock::Result { id: "b".into(), result_id: r.id.clone(), comment: String::new(), parts: Default::default() }], ..Default::default() });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.stataxis");
    e.save_project(&path).unwrap();
    let other = Engine::new().unwrap();
    other.open_project(&path).unwrap();
    assert_eq!(other.rows(&d.id, 0, 9).unwrap(), e.rows(&d.id, 0, 9).unwrap());
    assert!(!stale(&other, &r.id));
    // The previous format has no tables inside and still opens.
    let old = r#"{"format":"stataxis-project","version":1,"app_version":"0.1.0","name":"Antiguo","created_at":0,"modified_at":0,"seed":42,"datasets":[{"id":"ds_a","name":"ventas","source":{"type":"sample","name":"ventas_retail"},"recipe":[]}],"views":[],"results":[],"notes":"","report":[]}"#;
    std::fs::write(&path, old).unwrap();
    assert_eq!(other.open_project(&path).unwrap().name, "Antiguo");
    assert!(other.datasets()[0].rows > 0);
}

#[test]
fn work_is_recovered_after_a_failure() {
    let dir = tempfile::tempdir().unwrap();
    let start = || {
        let e = Engine::new().unwrap();
        e.set_recovery_dir(dir.path()).unwrap();
        e
    };
    let e = start();
    table(&e, "x\n1\n2");
    e.autosave(Some("/tmp/p.stataxis".into())).unwrap();
    let other = start();
    assert!(other.recoverable().is_empty(), "the first program is still open");
    drop(e);
    let left = other.recoverable();
    assert_eq!((left.len(), left[0].path.as_deref()), (1, Some("/tmp/p.stataxis")));
    other.recover(&left[0].id).unwrap();
    assert_eq!(other.datasets()[0].rows, 2);
    assert!(other.recoverable().is_empty());
    other.forget_autosave();
    drop(other);
    assert!(start().recoverable().is_empty(), "nothing is offered after a normal close");
}

#[test]
fn rows_are_sorted_filtered_and_searched_in_place() {
    let e = Engine::new().unwrap();
    let d = table(&e, "g\tx\nb\t3\na\t1\nb\t2\na\t1");
    e.derive_column(&d.id, "doble", "x*2").unwrap();
    let t = e.edit_table(&d.id, &edits(json!([{"op":"sort","keys":[{"column":"g"},{"column":"doble","descending":true}]}]))).unwrap();
    assert_eq!(json!(e.rows(&d.id, 0, 9).unwrap()), json!([["a", 1.0, 2.0], ["a", 1.0, 2.0], ["b", 3.0, 6.0], ["b", 2.0, 4.0]]));
    assert_eq!(t.calculated, ["doble"]);
    assert_eq!(e.edit_table(&d.id, &edits(json!([{"op":"dedupe"}]))).unwrap().rows, 3);
    assert_eq!(e.check_filter(&d.id, "doble>3").unwrap(), [2, 3]);
    assert_eq!(e.edit_table(&d.id, &edits(json!([{"op":"keep","condition":"doble>3 & g<>\"a\""}]))).unwrap().rows, 2);
    assert!(e.edit_table(&d.id, &edits(json!([{"op":"keep","condition":"x>100"}]))).is_err());
    let s: stataxis_io::reshape::Search = serde_json::from_value(json!({"text":"B"})).unwrap();
    assert_eq!(e.find(&d.id, &s).unwrap(), (vec![(0, 0), (1, 0)], 2));
    e.edit_table(&d.id, &edits(json!([{"op":"replace","search":{"text":"b"},"with":"zona"}, {"op":"replace","search":{"text":"3","columns":["x"]},"with":"2,5"}]))).unwrap();
    assert_eq!(json!(e.rows(&d.id, 0, 9).unwrap()), json!([["zona", 2.5, 5.0], ["zona", 2.0, 4.0]]));
    e.undo(&d.id).unwrap();
    e.undo(&d.id).unwrap();
    assert_eq!(e.undo(&d.id).unwrap().rows, 4);
}

#[test]
fn calculated_columns_are_checked_before_they_are_kept() {
    let e = Engine::new().unwrap();
    let d = table(&e, "x\n1\n4");
    e.derive_column(&d.id, "raiz", "raiz(x)").unwrap();
    e.derive_column(&d.id, "mas", "raiz+1").unwrap();
    let p = e.check_formula(&d.id, None, "mas > 2").unwrap();
    let shown: Vec<_> = p.sample.iter().map(|v| stataxis_core::i18n::local(v.as_str().unwrap()).into_owned()).collect();
    assert_eq!((json!(p.kind), shown), (json!("boolean"), vec!["No".into(), "Sí".into()]));
    assert!(e.check_formula(&d.id, Some("raiz"), "mas+1").is_err(), "it would depend on itself");
    assert_eq!(e.check_formula(&d.id, Some("raiz"), "x+1").unwrap().sample, [json!(2.0), json!(5.0)]);
    let t = e.derive_column(&d.id, "raiz", "x*10").unwrap();
    assert_eq!(t.calculated, ["raiz", "mas"]);
    assert_eq!(e.rows(&d.id, 0, 1).unwrap()[0], [json!(1.0), json!(10.0), json!(11.0)]);
    assert!(e.derive_column(&d.id, "x", "1").is_err());
}

#[test]
fn a_table_changes_shape_in_a_new_one() {
    let e = Engine::new().unwrap();
    let d = table(&e, "a\tb\n1\t3\n2\t4");
    let s = e.reshape(&d.id, &Reshape::Stack { columns: vec!["a".into(), "b".into()], keep: vec![], value: None, label: None }, None).unwrap();
    assert_eq!((s.rows, s.columns[0].name.as_str(), s.name.as_str()), (4, "columna", "Tabla 1 (apilada)"));
    let u = e.reshape(&s.id, &Reshape::Unstack { label: "columna".into(), value: "valor".into(), keep: vec![] }, Some("otra".into())).unwrap();
    assert_eq!(e.rows(&u.id, 0, 9).unwrap(), e.rows(&d.id, 0, 9).unwrap());
    let c = e.reshape(&d.id, &Reshape::Copy { condition: "a=2".into() }, None).unwrap();
    assert_eq!((c.rows, e.dataset(&d.id).unwrap().rows), (1, 2));
}

#[test]
fn the_look_of_a_chart_and_the_pictures_are_kept() {
    let e = Engine::new().unwrap();
    let d = table(&e, "x\ty\n1\t5\n2\t7\n4\t9\n8\t2");
    let r = describe(&e, &d.id, "x", None).unwrap();
    let chart = r.result.charts[0].id.clone();
    let style = |v: Value| serde_json::from_value::<stataxis_core::ChartStyle>(v).unwrap();
    assert!(e.style_chart(&r.id, &chart, style(json!({ "colors": ["azul"] }))).is_err());
    e.style_chart(&r.id, &chart, style(json!({ "title": "Mío", "colors": ["#aa2255"] }))).unwrap();
    // The same analysis keeps its look; another column only keeps the colours.
    let again = |column: &str| {
        let r = RunRequest { kind: "stats.describe".into(), params: json!({ "columns": [column] }), dataset_id: Some(d.id.clone()), replace: Some(r.id.clone()), ..Default::default() };
        e.run(r, Origin::Gui, CancellationToken::new()).unwrap().result.charts[0].style.clone()
    };
    assert_eq!(again("x").title.as_deref(), Some("Mío"));
    let other = again("y");
    assert!(other.title.is_none() || r.result.charts[0].title == e.result(&r.id).unwrap().result.charts[0].title);
    assert_eq!(other.colors, ["#aa2255"]);

    let png = e.chart_png(&r.id, &chart, 1.0).unwrap();
    assert_eq!(png.width, 720);
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, png.data).unwrap();
    let (used, unused) = (e.add_image("a.png", &bytes).unwrap(), e.add_image("b.png", &bytes).unwrap());
    let report = vec![
        ReportBlock::Result { id: "b".into(), result_id: r.id.clone(), comment: "Dos palabras".into(), parts: Default::default() },
        ReportBlock::Image { id: "i".into(), image_id: used.id.clone(), title: "Montaje".into(), number: Some("9b".into()), width: 80 },
    ];
    e.set_project(ProjectState { report, ..Default::default() });
    let o = e.outline().unwrap();
    let figures: Vec<_> = o.items.iter().map(|i| i.caption.place).collect();
    assert!(figures.windows(2).all(|w| w[0] < w[1]), "in the order of the document: {figures:?}");
    assert_eq!(o.items.last().unwrap().caption.number, "9b");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.stataxis");
    e.save_project(&path).unwrap();
    let other = Engine::new().unwrap();
    other.open_project(&path).unwrap();
    assert_eq!(other.image(&used.id).unwrap().width, 720);
    assert!(other.image(&unused.id).is_err(), "what the report does not show is not saved");
    assert_eq!(other.result(&r.id).unwrap().result.charts[0].style.colors, ["#aa2255"]);
}

/// Reference values from statsmodels 0.14 (`OLSInfluence`).
#[test]
fn the_residuals_go_to_the_rows_they_belong_to() {
    let e = Engine::new().unwrap();
    let d = table(&e, "x\ty\n1\t2,1\n2\t3,9\n3\t6,2\n4\t99\n5\t9,8\n9\t\n6\t12,5\n7\t13,6");
    let r = RunRequest { kind: "models.regression".into(), params: json!({ "formula": "y ~ x" }), dataset_id: Some(d.id.clone()), filter: Some("x<>4".into()), ..Default::default() };
    let r = e.run(r, Origin::Gui, CancellationToken::new()).unwrap();
    let keys: Vec<String> = e.savable(&r.id).unwrap().into_iter().map(|c| c.0).collect();
    assert_eq!(keys, ["residuals", "fitted", "standardized", "leverage", "cook"]);
    let t = e.save_columns(&r.id, &keys).unwrap();
    assert_eq!(t.columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["x", "y", "RESIDUOS", "PREDICHOS", "RESIDUOS_EST", "LEVERAGE", "COOK"]);
    let rows = e.rows(&d.id, 0, 9).unwrap();
    for (row, want) in REFERENCE {
        for (got, want) in rows[row][2..].iter().zip(want) {
            assert!((got.as_f64().unwrap() - want).abs() < 1e-9, "{row}: {got} {want}");
        }
    }
    for empty in [3, 5] {
        assert!(rows[empty][2..].iter().all(Value::is_null));
    }
    assert!(!stale(&e, &r.id), "adding columns does not change the data of the result");
    assert_eq!(e.save_columns(&r.id, &["cook".into()]).unwrap().columns.last().unwrap().name, "COOK_2");
    e.edit_table(&d.id, &edits(json!([{"op":"write","row":0,"column":1,"cells":[["3"]]}]))).unwrap();
    assert!(e.save_columns(&r.id, &keys).is_err());
}

const REFERENCE: [(usize, [f64; 5]); 6] = [
    (0, [0.008333333333331083, 2.091666666666669, 0.03324965477685197, 0.4880952380952382, 0.0005270595494648052]),
    (1, [-0.1666666666666683, 4.066666666666668, -0.5725815728035644, 0.30952380952380953, 0.07348354392559733]),
    (2, [0.15833333333333321, 6.041666666666667, 0.5061014340337855, 0.20238095238095238, 0.03249520332856657]),
    (4, [-0.19166666666666643, 9.991666666666667, -0.6126491043566874, 0.20238095238095238, 0.047617624822193075]),
    (6, [0.533333333333335, 11.966666666666665, 1.832261032971394, 0.30952380952380953, 0.7524714897981069]),
    (7, [-0.34166666666666323, 13.941666666666663, -1.363235845851285, 0.48809523809523797, 0.8859871026507973]),
];

/// Reference values from `pandas.pivot_table` on the same rows.
#[test]
fn the_business_tools_run_on_a_table() {
    let e = Engine::new().unwrap();
    let d = table(&e, "fecha\tzona\tventas\n2024-01-15\tNorte\t10\n2024-02-10\tSur\t20\n2024-05-01\tNorte\t5\n2024-05-20\tSur\t7\n2024-06-02\tSur\t8");
    let run = |kind: &str, params: Value| e.run(serde_json::from_value(json!({ "kind": kind, "dataset_id": d.id, "params": params })).unwrap(), Origin::Gui, CancellationToken::new());
    let r = run(
        "business.pivot",
        json!({ "rows": [{ "column": "zona" }], "columns": [{ "column": "fecha", "group": "quarter" }], "values": [{ "column": "ventas", "stat": "sum" }] }),
    )
    .unwrap();
    let values: Vec<Vec<Option<f64>>> = r.result.tables[0].rows.iter().map(|r| r[1..].iter().map(|c| c.as_f64()).collect()).collect();
    assert_eq!(values, [[Some(10.0), Some(5.0), Some(15.0)], [Some(20.0), Some(15.0), Some(35.0)], [Some(30.0), Some(20.0), Some(50.0)]]);
    let r = run("business.chart", json!({ "kind": "area", "x": { "column": "fecha", "group": "month" }, "y": [{ "column": "ventas", "stat": "mean" }] })).unwrap();
    assert_eq!(r.result.charts.len(), 1);
    // The what-if tools work without a table.
    let model = json!({ "inputs": [{ "name": "precio", "value": 10.0 }, { "name": "unidades", "value": 100.0 }], "equations": [{ "name": "beneficio", "expression": "precio * unidades - 600" }], "output": "beneficio", "goal": 900.0, "change": "precio" });
    let r = e.run(serde_json::from_value(json!({ "kind": "business.goal_seek", "params": model })).unwrap(), Origin::Gui, CancellationToken::new()).unwrap();
    assert!((r.result.metric("solution").unwrap() - 15.0).abs() < 1e-9);
}
