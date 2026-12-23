use super::*;
use calamine::{open_workbook_auto_from_rs, Data, Reader};
use stataxis_core::*;
use std::io::Read;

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
    let s = |n: &str| BarSeries { name: n.into(), values: vec![1.0, -2.0, f64::NAN], ..Default::default() };
    let shaded = LineSeries { area: Area::Stacked, ..LineSeries::new("s", &x, &y) };
    let cats: Vec<String> = ["uno", "dos", "tres"].map(String::from).to_vec();
    let data = vec![
        ChartData::Histogram { edges: vec![0.0, 1.0, 2.0], counts: vec![3.0, 4.0], lines: vec![line.clone().secondary()], markers: vec![Marker::x(1.0, "Media")] },
        ChartData::Line { series: vec![line.clone(), line.clone().step().dashed()], bands: vec![Band::new("b", &x, &x, &y)], points: vec![set.clone()], markers: vec![Marker::y(2.0, "y")], x_axis: AxisKind::Time },
        ChartData::Scatter { points: vec![set.clone()], lines: vec![line], bands: vec![], markers: vec![], vectors: vec![set] },
        ChartData::Bar { categories: cats.clone(), series: vec![s("a"), s("b")], horizontal: true, stacked: false, markers: vec![], lines: vec![] },
        ChartData::Bar { categories: cats.clone(), series: vec![s("a"), s("b")], horizontal: false, stacked: true, markers: vec![Marker::y(1.0, "m")], lines: vec![s("c")] },
        ChartData::Box { groups: vec![BoxGroup { name: "g".into(), low: 0.0, q1: 1.0, median: 2.0, q3: 3.0, high: 4.0, mean: 2.1, outliers: vec![9.0] }] },
        ChartData::Heatmap { x: cats.clone(), y: cats[..1].to_vec(), values: vec![vec![1.0, -0.5, f64::NAN]], min: -1.0, max: 1.0 },
        ChartData::Contour { x: vec![0.0, 1.0, 2.0], y: vec![0.0, 1.0], values: vec![vec![0.0, 1.0, 2.0], vec![1.0, f64::NAN, 3.0]], lines: vec![LevelLine { value: 0.5, segments: vec![[0.5, 0.0, 0.0, 0.5]] }], points: vec![PointSet::new("a", &[1.0], &[0.5])], corners: vec![] },
        ChartData::Contour { x: vec![0.0, 0.5, 1.0], y: vec![0.0, 0.866], values: vec![vec![0.0, 1.0, 2.0], vec![1.0, 2.0, 3.0]], lines: vec![], points: vec![], corners: cats.clone() },
        ChartData::Dendrogram { labels: cats.clone(), merges: vec![Merge { left: 0, right: 2, height: 1.0, size: 2 }, Merge { left: 3, right: 1, height: 2.0, size: 3 }], cut: 1.5 },
        ChartData::Graph { nodes: vec![GraphNode { id: "a".into(), label: "A<".into(), role: "input".into(), depth: 0 }, GraphNode { id: "b".into(), label: "B".into(), role: "output".into(), depth: 1 }], edges: vec![("a".into(), "b".into())] },
        ChartData::Scatter { points: vec![PointSet::sized("t", &x, &y, &x)], lines: vec![], bands: vec![], markers: vec![], vectors: vec![] },
        ChartData::Line { series: vec![shaded.clone(), shaded, LineSeries::new("a", &x, &y).secondary()], bands: vec![], points: vec![], markers: vec![], x_axis: AxisKind::Value },
        ChartData::Bar { categories: cats.clone(), series: vec![s("a")], horizontal: false, stacked: false, markers: vec![], lines: vec![BarSeries { secondary: true, area: Area::Filled, ..s("c") }] },
        ChartData::Pie { categories: cats.clone(), values: vec![1.0, 0.0, 3.0] },
        ChartData::Pie { categories: cats[..1].to_vec(), values: vec![1.0] },
        ChartData::Matrix { names: cats[..2].to_vec(), columns: vec![x.clone(), y.clone()], correlations: vec![vec![1.0, 0.9], vec![0.9, 1.0]], groups: vec!["g".into()], codes: vec![0; 50] },
        // Empty data must not break the document.
        ChartData::Line { series: vec![], bands: vec![], points: vec![], markers: vec![], x_axis: AxisKind::Value },
        ChartData::Bar { categories: vec![], series: vec![], horizontal: true, stacked: false, markers: vec![], lines: vec![] },
        ChartData::Box { groups: vec![] },
        ChartData::Dendrogram { labels: vec![], merges: vec![], cut: 0.0 },
    ];
    a.charts = data.into_iter().enumerate().map(|(i, d)| Chart::new(&format!("c{i}"), "Gráfico", d).labels("x", "y")).map(|c| Chart { y2_label: "y2".into(), ..c }).collect();
    let r = ResultRecord { id: "r1".into(), kind: "stats.x".into(), params: serde_json::json!({}), dataset_id: None, dataset_name: Some("datos".into()), filter: None, selected: None, fingerprint: None, seed: 7, origin: Origin::Gui, created_at: 0, duration_ms: 1, result: a };
    let block = Block::Result { record: Box::new(r), comment: "Comentario".into(), parts: BTreeMap::new() };
    Document::new("Informe", vec![Block::Heading { text: "Sección".into(), level: 1 }, block.clone(), Block::Note { text: "Nota".into() }, block])
}

#[test]
fn html_is_escaped_complete_and_printable() {
    let h = to_html(&sample());
    assert!(h.contains("Prueba &lt;t&gt; &amp; más") && !h.contains("<t>"));
    assert_eq!(h.matches("<svg").count(), 42);
    assert!(h.contains("@media print") && h.contains("Se muestran 200 de 250 filas") && h.contains("Semilla: 7"));
    for bad in ["\u{E000}", "\u{E001}", "NaN", "inf", "<script", "url(#c)"] {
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
    let m = to_markdown(&d, None).0;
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
        ReportBlock::Result { id: "1".into(), result_id: "r1".into(), comment: String::new(), parts: BTreeMap::new() },
        ReportBlock::Heading { id: "2".into(), text: "Fin".into(), level: 1 },
        ReportBlock::Result { id: "3".into(), result_id: "borrado".into(), comment: String::new(), parts: BTreeMap::new() },
    ];
    let d = Document::from_project(&p);
    assert!(matches!(&d.blocks[..], [Block::Result { .. }, Block::Heading { .. }]));
}

fn picture_of(width: u32, height: u32) -> ImageEntry {
    let mut png = Vec::new();
    image::DynamicImage::new_rgb8(width, height).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    picture("img", "foto.png", &png).unwrap()
}

/// Sample with a cover, a picture and numbers written by hand.
fn report() -> Document {
    let mut d = sample();
    let Block::Result { parts, .. } = &mut d.blocks[1] else { panic!() };
    for i in 3..21 {
        parts.insert(format!("chart:c{i}"), Part { hidden: true, ..Part::default() });
    }
    parts.insert("chart:c1".into(), Part { number: Some("1b".into()), title: Some("Serie & banda".into()), ..Part::default() });
    parts.insert("table:t".into(), Part { number: Some("9".into()), ..Part::default() });
    d.images.push(picture_of(3_000, 1_500));
    d.blocks.insert(2, Block::Image { image_id: "img".into(), title: "Montaje".into(), number: None, width: 50 });
    d.layout = ReportLayout { cover: true, subtitle: "Trabajo".into(), authors: "Ana\nLuis".into(), date: "2026".into(), logos: vec!["img".into()], header: "Prácticas \"A\"".into(), ..ReportLayout::default() };
    d
}

#[test]
fn numbers_follow_the_order_and_admit_letters() {
    let d = report();
    let all: Vec<(String, String)> = outline::captions(&d).iter().flat_map(|b| b.iter().map(|(k, c)| (k.clone(), c.number.clone()))).collect();
    let of = |k: &str| all.iter().filter(|(a, _)| a == k).map(|(_, n)| n.as_str()).collect::<Vec<_>>();
    // 1, 1b, 2 in the first result; 3 is the picture; the second starts at 4.
    assert_eq!((of("chart:c0"), of("chart:c1"), of("chart:c2"), of("image")), (vec!["1", "4"], vec!["1b", "5"], vec!["2", "6"], vec!["3"]));
    assert_eq!((of("table:t"), of("chart:c3")), (vec!["9", "10"], vec!["7"]));
    let h = to_html(&d);
    assert!(h.contains("<b>Figura 1b.</b> Serie &amp; banda") && h.contains("<b>Tabla 9.</b>") && h.contains("class=\"cover\""));
    assert!(h.contains("counter(page)") && h.contains("Prácticas \\22 A\\22 "));
}

#[test]
fn words_by_section() {
    assert_eq!(words("La media — 3,5 mm — sube (p < 0,01)."), 7);
    let mut d = Document::new("T", vec![Block::Note { text: "uno dos".into() }, Block::Heading { text: "Apartado uno".into(), level: 1 }, Block::Note { text: "a b c".into() }]);
    d.notes = "tres".into();
    let o = outline(&d);
    assert_eq!(o.sections.iter().map(|s| s.words).collect::<Vec<_>>(), [3, 5]);
    assert_eq!((o.words, o.tables), (8, 0));
}

#[test]
fn pictures_are_reduced() {
    let e = picture_of(3_000, 1_500);
    assert_eq!((e.width, e.height, e.mime.as_str()), (2_000, 1_000, "image/png"));
    assert!(picture("x", "x", b"nada").is_err());
}

fn part(zip: &[u8], name: &str) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
    let mut s = String::new();
    z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

#[test]
fn word_tables_stay_inside_the_margins() {
    let mut d = report();
    // A table far wider than the page.
    let columns: Vec<(String, NumberFormat)> = (0..30).map(|i| (format!("Columna número {i}"), NumberFormat::Auto)).collect();
    let borrowed: Vec<(&str, NumberFormat)> = columns.iter().map(|(n, f)| (n.as_str(), *f)).collect();
    let mut t = ResultTable::new("ancha", "Ancha", &borrowed);
    (0..5).for_each(|r| t.push((0..30).map(|c| if c == 0 { format!("fila {r} con un texto muy largo que debe partirse en varias líneas sin salirse").into() } else { (f64::from(r * c) * 1234.567).into() }).collect()));
    let Block::Result { record, .. } = &mut d.blocks[1] else { panic!() };
    record.result.tables.push(t);
    let bytes = to_docx(&d).unwrap();
    let doc = part(&bytes, "word/document.xml");
    let mut grids = 0;
    for grid in doc.split("<w:tblGrid>").skip(1) {
        let widths: Vec<f64> = grid.split("</w:tblGrid>").next().unwrap().split("w:w=\"").skip(1).map(|w| w.split('"').next().unwrap().parse().unwrap()).collect();
        assert!(widths.iter().sum::<f64>() <= 9_075.0 && widths.iter().all(|w| *w > 100.0), "{widths:?}");
        grids += 1;
    }
    assert!(grids >= 6, "{grids}");
    // Every table row has as many cells as its grid.
    for table in doc.split("<w:tbl>").skip(1) {
        let table = table.split("</w:tbl>").next().unwrap();
        let n = table.matches("<w:gridCol").count();
        assert!(table.split("<w:tr>").skip(1).all(|r| r.matches("<w:tc>").count() == n));
    }
    assert!(doc.contains("SEQ Tabla \\* ARABIC \\r 9 ") && doc.contains("<w:t xml:space=\"preserve\">1b</w:t>") && doc.contains("<w:titlePg/>"));
    assert!(part(&bytes, "word/header1.xml").contains("Prácticas &quot;A&quot;") && part(&bytes, "word/footer1.xml").contains(" PAGE "));
    assert!(part(&bytes, "docProps/core.xml").contains("<dc:creator>Ana; Luis</dc:creator>"));
    if let Ok(dir) = std::env::var("STATAXIS_KEEP") {
        for f in [Format::Docx, Format::Html, Format::Markdown, Format::Xlsx] {
            export(&d, f, &std::path::Path::new(&dir).join(format!("informe.{}", f.extension()))).unwrap();
        }
    }
}

#[test]
fn styled_charts() {
    let x: Vec<f64> = (0..50).map(f64::from).collect();
    let mut c = Chart::new("c", "Título", ChartData::Line { series: vec![LineSeries::new("a", &x, &x)], bands: vec![], points: vec![], markers: vec![], x_axis: AxisKind::Value });
    let plain = svg::render(&c);
    assert!(plain.contains("stroke-width=\"1.80\"") && !plain.contains("@"));
    c.style = ChartStyle { title: Some("Otro".into()), x_max: Some(10.0), colors: vec!["#112233".into()], width: Some(2.0), background: Some("#FFFFEE".into()), show_title: true, ..ChartStyle::default() };
    c.style.check().unwrap();
    let s = svg::standalone(&c);
    assert!(s.contains("stroke-width=\"3.60\"") && s.contains("#112233") && s.contains("fill=\"#FFFFEE\"") && s.contains(">Otro</text>") && !s.contains("var("));
    // 40 is only a mark of the vertical axis.
    assert_eq!((s.matches(">10</text>").count(), s.matches(">40</text>").count(), plain.matches(">40</text>").count()), (1, 1, 2));
    let (png, w, h) = svg::png(&c, 2.0).unwrap();
    assert!(png.starts_with(b"\x89PNG") && w == 1_440 && h > 600);
    assert!(ChartStyle { colors: vec!["red\"/>".into()], ..ChartStyle::default() }.check().is_err());
    assert!(ChartStyle { x_min: Some(2.0), x_max: Some(1.0), ..ChartStyle::default() }.check().is_err());
}

#[test]
fn markdown_keeps_its_figures_in_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    export(&report(), Format::Markdown, &dir.path().join("informe.md")).unwrap();
    let text = std::fs::read_to_string(dir.path().join("informe.md")).unwrap();
    assert!(text.contains("](<informe_figuras/02-figura-1b.png>)"));
    assert!(dir.path().join("informe_figuras/02-figura-1b.png").exists());
}
