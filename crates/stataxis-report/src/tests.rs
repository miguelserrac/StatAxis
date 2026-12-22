use super::*;
use calamine::{open_workbook_auto_from_rs, Data, Reader};
use stataxis_core::*;

fn sample() -> Document {
    let mut a = AnalysisResult::new(Module::Stats, "Prueba <t> & más");
    a.metrics.push(Metric::new("t", "Estadístico", 1234.5));
    a.metrics.push(Metric::new("p", "Valor p", 0.0001).format(NumberFormat::PValue).tone(Status::Ok));
    a.interpretation.push("Hay | diferencias".into());
    a.assumptions.push(AssumptionCheck { key: "n".into(), name: "Normalidad".into(), status: Status::Warn, statistic: None, p_value: None, explanation: "Colas largas".into(), action: None });
    let mut t = ResultTable::new("t", "Tabla", &[("Grupo", NumberFormat::Auto), ("Media", NumberFormat::Percent)]);
    (0..250).for_each(|i| t.push(vec!["=1+1".into(), (i as f64 / 100.0).into()]));
    a.tables.push(t);
    let x: Vec<f64> = (0..50).map(f64::from).collect();
    let mut y: Vec<f64> = x.iter().map(|v| v * v).collect();
    y[3] = f64::NAN;
    let line = LineSeries::new("a", &x, &y);
    let set = PointSet::new("p", &x, &y);
    let s = |n: &str| BarSeries { name: n.into(), values: vec![1.0, -2.0, f64::NAN] };
    let cats: Vec<String> = ["uno", "dos", "tres"].map(String::from).to_vec();
    let data = vec![
        ChartData::Histogram { edges: vec![0.0, 1.0, 2.0], counts: vec![3.0, 4.0], lines: vec![line.clone().secondary()], markers: vec![Marker::x(1.0, "Media")] },
        ChartData::Line { series: vec![line.clone(), line.clone().step().dashed()], bands: vec![Band::new("b", &x, &x, &y)], points: vec![set.clone()], markers: vec![Marker::y(2.0, "y")], x_axis: AxisKind::Time },
        ChartData::Scatter { points: vec![set.clone()], lines: vec![line], bands: vec![], markers: vec![], vectors: vec![set] },
        ChartData::Bar { categories: cats.clone(), series: vec![s("a"), s("b")], horizontal: true, stacked: false, markers: vec![], lines: vec![] },
        ChartData::Bar { categories: cats.clone(), series: vec![s("a"), s("b")], horizontal: false, stacked: true, markers: vec![Marker::y(1.0, "m")], lines: vec![s("c")] },
        ChartData::Box { groups: vec![BoxGroup { name: "g".into(), low: 0.0, q1: 1.0, median: 2.0, q3: 3.0, high: 4.0, mean: 2.1, outliers: vec![9.0] }] },
        ChartData::Heatmap { x: cats.clone(), y: cats[..1].to_vec(), values: vec![vec![1.0, -0.5, f64::NAN]], min: -1.0, max: 1.0 },
        ChartData::Dendrogram { labels: cats.clone(), merges: vec![Merge { left: 0, right: 2, height: 1.0, size: 2 }, Merge { left: 3, right: 1, height: 2.0, size: 3 }], cut: 1.5 },
        ChartData::Graph { nodes: vec![GraphNode { id: "a".into(), label: "A<".into(), role: "input".into(), depth: 0 }, GraphNode { id: "b".into(), label: "B".into(), role: "output".into(), depth: 1 }], edges: vec![("a".into(), "b".into())] },
        // Empty data must not break the document.
        ChartData::Line { series: vec![], bands: vec![], points: vec![], markers: vec![], x_axis: AxisKind::Value },
        ChartData::Bar { categories: vec![], series: vec![], horizontal: true, stacked: false, markers: vec![], lines: vec![] },
        ChartData::Box { groups: vec![] },
        ChartData::Dendrogram { labels: vec![], merges: vec![], cut: 0.0 },
    ];
    a.charts = data.into_iter().enumerate().map(|(i, d)| Chart::new(&format!("c{i}"), "Gráfico", d).labels("x", "y")).collect();
    let r = ResultRecord { id: "r1".into(), kind: "stats.x".into(), params: serde_json::json!({}), dataset_id: None, dataset_name: Some("datos".into()), filter: None, selected: None, fingerprint: None, seed: 7, origin: Origin::Gui, created_at: 0, duration_ms: 1, result: a };
    let block = Block::Result { record: Box::new(r), comment: "Comentario".into() };
    Document::new("Informe", vec![Block::Heading { text: "Sección".into() }, block.clone(), Block::Note { text: "Nota".into() }, block])
}

#[test]
fn html_is_escaped_complete_and_printable() {
    let h = to_html(&sample());
    assert!(h.contains("Prueba &lt;t&gt; &amp; más") && !h.contains("<t>"));
    assert_eq!(h.matches("<svg").count(), 26);
    assert!(h.contains("@media print") && h.contains("Se muestran 200 de 250 filas") && h.contains("Semilla: 7"));
    for bad in ["NaN", "inf", "<script", "url(#c)"] {
        assert!(!h.contains(bad), "{bad}: {:?}", h.find(bad).map(|i| h.get(i.saturating_sub(200)..i + 20)));
    }
    let count = |t: &str| (h.matches(&format!("<{t}")).count(), h.matches(&format!("</{t}>")).count());
    for t in ["section", "svg", "table", "figure", "tr", "ul"] {
        let (a, b) = count(t);
        assert_eq!(a, b, "{t}");
    }
}

#[test]
fn markdown_and_json() {
    let d = sample();
    let m = to_markdown(&d);
    assert!(m.contains("| Estadístico | 1234,5 |") && m.contains("- Hay \\| diferencias") && m.contains("## Sección"));
    let back: Document = serde_json::from_slice(&render(&d, Format::Json).unwrap()).unwrap();
    assert_eq!(back.results().count(), 2);
    assert_eq!(back.results().next().unwrap().result.tables[0].rows.len(), 250);
}

#[test]
fn workbook_keeps_numbers_and_all_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("informe.xlsx");
    export(&sample(), Format::Xlsx, &path).unwrap();
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    let mut b = open_workbook_auto_from_rs(std::io::Cursor::new(std::fs::read(&path).unwrap())).unwrap();
    let names = b.sheet_names();
    assert_eq!(names, ["Informe", "Prueba <t> & más", "Prueba <t> & más 2"]);
    let r = b.worksheet_range(&names[1]).unwrap();
    let rows: Vec<_> = r.rows().filter(|r| r[0] == Data::String("=1+1".into())).collect();
    assert_eq!(rows.len(), 250);
    assert!(matches!(rows[249][1], Data::Float(v) if (v - 2.49).abs() < 1e-12));
}

#[test]
fn notebook_order_and_empty_reports() {
    let mut p = ProjectManifest::new("P");
    assert!(render(&Document::from_project(&p), Format::Html).is_err());
    p.results = sample().results().take(1).cloned().collect();
    p.report = vec![
        ReportBlock::Result { id: "1".into(), result_id: "r1".into(), comment: String::new() },
        ReportBlock::Heading { id: "2".into(), text: "Fin".into() },
        ReportBlock::Result { id: "3".into(), result_id: "borrado".into(), comment: String::new() },
    ];
    let d = Document::from_project(&p);
    assert!(matches!(&d.blocks[..], [Block::Result { .. }, Block::Heading { .. }]));
}
