use crate::outline::{captions, chart_key, heading, hidden, table_key, Caption};
use crate::svg::{escape, render, COLOR_VARS};
use crate::{data_url, date_time, provenance, status_label, Block, Document, TABLE_ROWS};
use stataxis_core::i18n::{self, local};
use stataxis_core::{t, tf, project::Part, Cell, ResultRecord, ResultTable, Status};
use std::collections::BTreeMap;
use std::fmt::Write;

const CSS: &str = r#"
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--text);font:14px/1.55 "Segoe UI Variable","Segoe UI",Inter,system-ui,sans-serif}
main{max-width:980px;margin:0 auto;padding:32px 24px 48px}
h1{font-size:26px;line-height:1.25;margin:0 0 4px;font-weight:600}
h2{font-size:19px;margin:32px 0 10px;font-weight:600}
h3{font-size:16px;margin:0;font-weight:600}
h4{font-size:13px;margin:20px 0 6px;font-weight:600;color:var(--text2)}
.meta{color:var(--muted);font-size:12px;overflow-wrap:anywhere}
section{background:var(--card);border:1px solid var(--border);border-radius:8px;padding:18px 20px;margin:14px 0}
.note{white-space:pre-wrap;margin:12px 0}
.kpis{display:flex;flex-wrap:wrap;gap:8px;margin:14px 0 4px}
.kpi{border:1px solid var(--border);border-radius:6px;padding:7px 12px;min-width:112px}
.kpi span{display:block;font-size:11px;color:var(--muted)}
.kpi b,td.n{font-family:"Cascadia Mono","JetBrains Mono",Consolas,monospace;font-variant-numeric:tabular-nums}
.kpi b{font-weight:600;font-size:15px}
.ok{color:var(--ok)}.warn{color:var(--warn)}.violated{color:var(--bad)}
ul{margin:6px 0;padding-left:20px}
.checks{list-style:none;padding:0}.checks li{padding:5px 0 5px 10px;border-left:3px solid currentColor;margin:5px 0}
.checks span{color:var(--text)}
.wrap{overflow-x:auto}
table{border-collapse:collapse;width:100%;font-size:12px}
th{background:var(--soft);text-align:left;font-weight:600;border-bottom:1px solid var(--border);padding:5px 8px}
td{border-bottom:1px solid var(--border);padding:4px 8px}
tr.s td{font-weight:600;background:var(--soft)}th.n,td.n{text-align:right;white-space:nowrap}td.n{font-size:11.5px}
svg{display:block;width:100%;height:auto;font:11px "Segoe UI",Inter,system-ui,sans-serif}
svg text{fill:var(--text2)}svg .v{fill:var(--text);font-size:10px}svg .grid{stroke:var(--border)}svg .axis{stroke:var(--muted)}
svg .t{fill:var(--text);font-size:14px;font-weight:600}
figure{margin:18px 0 0}figcaption{font-size:13px;margin-top:6px;text-align:center;color:var(--text2)}figcaption b,h4 b{color:var(--text)}
figure img{display:block;margin:0 auto;height:auto}h2.sub{font-size:16.5px}
.cover{text-align:center;padding:48px 0 40px}.cover h1{font-size:32px;margin:56px 0 10px}.cover .logos{display:flex;flex-wrap:wrap;justify-content:center;align-items:center;gap:36px}.cover img{max-height:96px;max-width:240px}.cover .subtitle{font-size:18px;color:var(--text2);margin:0 0 40px}.cover .authors{font-size:15px;white-space:pre-line}.cover .date{color:var(--muted)}
@media print{body{background:#fff;font-size:11px;-webkit-print-color-adjust:exact;print-color-adjust:exact}main{max-width:none;padding:0}section{border:0;border-top:1px solid var(--border);border-radius:0;padding:12px 0}figure,.kpis,tr,.checks li{break-inside:avoid}h2,h3,h4{break-after:avoid}.cover{break-after:page;padding-top:30mm}.cover h1{margin-top:45mm}.wrap{overflow:visible}thead{display:table-header-group}}
"#;

pub fn to_html(d: &Document) -> String {
    i18n::with(d.lang, || local(&page(d)).into_owned())
}

/// Text inside a CSS string.
fn css_text(s: &str) -> String {
    local(s).chars().map(|c| if c.is_alphanumeric() || " .,:;()-".contains(c) { c.to_string() } else { format!("\\{:x} ", c as u32) }).collect()
}

/// Header and page numbers of the printed pages; the cover has neither.
fn page_rules(d: &Document) -> String {
    let mut o = String::from("@page{size:A4;margin:20mm 18mm 18mm");
    let font = "font:9pt 'Segoe UI',Inter,system-ui,sans-serif;color:#6B7280";
    if !d.layout.header.trim().is_empty() {
        let _ = write!(o, ";@top-center{{content:\"{}\";{font}}}", css_text(d.layout.header.trim()));
    }
    if d.layout.page_numbers {
        let _ = write!(o, ";@bottom-center{{content:counter(page);{font}}}");
    }
    o.push('}');
    if d.layout.cover {
        o.push_str("@page:first{@top-center{content:none}@bottom-center{content:none}}");
    }
    o
}

fn cover(o: &mut String, d: &Document) {
    let l = &d.layout;
    o.push_str("<header class=\"cover\">\n");
    let logos: Vec<_> = l.logos.iter().filter_map(|id| d.image(id)).collect();
    if !logos.is_empty() {
        o.push_str("<div class=\"logos\">");
        for i in logos {
            let _ = write!(o, "<img src=\"{}\" alt=\"{}\">", data_url(i), escape(&i.name));
        }
        o.push_str("</div>\n");
    }
    let _ = writeln!(o, "<h1>{}</h1>", escape(&d.title));
    for (class, text) in [("subtitle", &l.subtitle), ("authors", &l.authors), ("date", &l.date)] {
        if !text.trim().is_empty() {
            let _ = writeln!(o, "<p class=\"{class}\">{}</p>", escape(text.trim()));
        }
    }
    o.push_str("</header>\n");
}

fn page(d: &Document) -> String {
    let mut o = String::new();
    let vars: String = COLOR_VARS.iter().map(|(k, v)| format!("--{k}:{v};")).collect();
    let _ = write!(
        o,
        "<!DOCTYPE html>\n<html lang=\"{}\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\n<title>{}</title>\n<style>:root{{color-scheme:light;{vars}--ok:#1B5E3C;--warn:#8A5A00;--bad:#8C2323}}{CSS}{}</style>\n</head>\n<body>\n<main>\n",
        d.lang.code(),
        escape(&d.title),
        page_rules(d),
    );
    if d.layout.cover {
        cover(&mut o, d);
    } else {
        let _ = write!(o, "<h1>{}</h1>\n<p class=\"meta\">{}</p>\n", escape(&d.title), tf!("Generado con StatAxis {} el {}", escape(&d.app_version), date_time(d.generated_at)));
    }
    if !d.notes.trim().is_empty() {
        let _ = writeln!(o, "<p class=\"note\">{}</p>", escape(d.notes.trim()));
    }
    for (b, own) in d.blocks.iter().zip(captions(d)) {
        match b {
            Block::Heading { text, level } => {
                let _ = writeln!(o, "<h2{}>{}</h2>", if *level > 1 { " class=\"sub\"" } else { "" }, escape(text));
            }
            Block::Note { text } => {
                let _ = writeln!(o, "<p class=\"note\">{}</p>", escape(text));
            }
            Block::Image { image_id, width, .. } => {
                if let (Some(i), Some(c)) = (d.image(image_id), own.get("image")) {
                    let _ = writeln!(o, "<figure><img src=\"{}\" alt=\"{}\" style=\"width:{width}%\">{}</figure>", data_url(i), escape(&c.title), below(c));
                }
            }
            Block::Result { record, comment, parts } => result(&mut o, record, comment, parts, &own, d.layout.provenance),
        }
    }
    if d.layout.datasets && !d.datasets.is_empty() {
        let _ = write!(o, "<h2>{}</h2>\n<section>", t!("Datos utilizados"));
        for s in &d.datasets {
            let _ = write!(o, "<h4>{}</h4><p class=\"meta\">{}</p>", escape(&s.name), escape(s.source.path().unwrap_or(t!("Conjunto interno del proyecto"))));
            if !s.recipe.is_empty() {
                o.push_str("<ul>");
                s.recipe.iter().for_each(|r| {
                    let _ = write!(o, "<li>{}</li>", escape(&r.describe()));
                });
                o.push_str("</ul>");
            }
        }
        o.push_str("</section>\n");
    }
    o.push_str("</main>\n</body>\n</html>\n");
    o
}

fn below(c: &Caption) -> String {
    format!("<figcaption><b>{}</b> {}</figcaption>", escape(&c.label()), escape(&c.title))
}

fn class(s: Status) -> &'static str {
    match s {
        Status::Ok => "ok",
        Status::Warn => "warn",
        Status::Violated => "violated",
    }
}

fn result(o: &mut String, r: &ResultRecord, comment: &str, parts: &BTreeMap<String, Part>, own: &BTreeMap<String, Caption>, origin: bool) {
    let a = &r.result;
    let shown = |key: &str| !hidden(parts, key);
    o.push_str("<section>\n");
    if let Some(title) = heading(a, parts) {
        let _ = write!(o, "<h3>{}</h3>\n<p class=\"meta\">{}</p>\n", escape(&title), escape(&a.subtitle));
    }
    if origin {
        let _ = writeln!(o, "<p class=\"meta\">{}</p>", escape(&provenance(r)));
    }
    if !comment.trim().is_empty() {
        let _ = writeln!(o, "<p class=\"note\">{}</p>", escape(comment.trim()));
    }
    if shown("metrics") && !a.metrics.is_empty() {
        o.push_str("<div class=\"kpis\">");
        for m in &a.metrics {
            let _ = write!(o, "<div class=\"kpi\"><span>{}</span><b class=\"{}\">{}</b></div>", escape(&m.label), m.tone.map_or("", class), escape(&m.value.display(m.format)));
        }
        o.push_str("</div>\n");
    }
    if shown("equation") && !a.equation.is_empty() {
        let _ = write!(o, "<h4>{}</h4>\n<p>{}</p>\n", t!("Ecuación"), escape(&a.equation));
    }
    if shown("interpretation") && !a.interpretation.is_empty() {
        let _ = write!(o, "<h4>{}</h4>\n<ul>", t!("Interpretación"));
        a.interpretation.iter().for_each(|t| {
            let _ = write!(o, "<li>{}</li>", escape(t));
        });
        o.push_str("</ul>\n");
    }
    if shown("assumptions") && !a.assumptions.is_empty() {
        let _ = write!(o, "<h4>{}</h4>\n<ul class=\"checks\">", t!("Supuestos y comprobaciones"));
        for c in &a.assumptions {
            let _ = write!(o, "<li class=\"{}\"><b>{}: {}.</b> <span>{}</span></li>", class(c.status), escape(&c.name), status_label(c.status), escape(&c.explanation));
        }
        o.push_str("</ul>\n");
    }
    for c in &a.charts {
        if let Some(caption) = own.get(&chart_key(&c.id)) {
            let _ = writeln!(o, "<figure>{}{}</figure>", render(c), below(caption));
        }
    }
    for t in &a.tables {
        if let Some(caption) = own.get(&table_key(&t.id)) {
            table(o, t, caption);
        }
    }
    o.push_str("</section>\n");
}

fn table(o: &mut String, t: &ResultTable, caption: &Caption) {
    let numeric: Vec<bool> = (0..t.columns.len()).map(|c| t.rows.iter().any(|r| matches!(r.get(c), Some(Cell::Num(_))))).collect();
    let n = |c: usize| if numeric.get(c) == Some(&true) { " class=\"n\"" } else { "" };
    let _ = write!(o, "<h4><b>{}</b> {}</h4>\n<div class=\"wrap\"><table><thead><tr>", escape(&caption.label()), escape(&caption.title));
    for (c, h) in t.columns.iter().enumerate() {
        let _ = write!(o, "<th{}>{}</th>", n(c), escape(&h.label));
    }
    o.push_str("</tr></thead><tbody>");
    for (i, r) in t.rows.iter().take(TABLE_ROWS).enumerate() {
        o.push_str(if t.strong.contains(&i) { "<tr class=\"s\">" } else { "<tr>" });
        for (c, v) in r.iter().enumerate() {
            let _ = write!(o, "<td{}>{}</td>", n(c), escape(&v.display(t.columns.get(c).map(|c| c.format).unwrap_or_default())));
        }
        o.push_str("</tr>");
    }
    o.push_str("</tbody></table></div>\n");
    if t.rows.len() > TABLE_ROWS {
        let _ = writeln!(o, "<p class=\"meta\">{}</p>", tf!("Se muestran {} de {} filas. La exportación a Excel las incluye todas.", TABLE_ROWS, t.rows.len()));
    }
}
