use crate::svg::{escape, render};
use crate::{date_time, provenance, status_label, Block, Document, TABLE_ROWS};
use stataxis_core::i18n::{self, local};
use stataxis_core::{t, tf, Cell, ResultRecord, ResultTable, Status};
use std::fmt::Write;

const CSS: &str = r#"
:root{color-scheme:light;--bg:#EFF1F4;--card:#FFF;--soft:#F5F6F8;--border:#DDE1E7;--text:#161B22;--text2:#4B5563;--muted:#6B7280;--accent:#0F5C75;--ok:#1B5E3C;--warn:#8A5A00;--bad:#8C2323;--s1:#0B7BA1;--s2:#C46A2B;--s3:#3E57A6;--s4:#2F8F6B;--s5:#9A5BB0;--s6:#B08A1E}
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
th.n,td.n{text-align:right;white-space:nowrap}td.n{font-size:11.5px}
svg{display:block;width:100%;height:auto;font:11px "Segoe UI",Inter,system-ui,sans-serif}
svg text{fill:var(--text2)}svg .v{fill:var(--text);font-size:10px}svg .grid{stroke:var(--border)}svg .axis{stroke:var(--muted)}
figure{margin:18px 0 0}figcaption{font-weight:600;font-size:13px;margin-bottom:6px}
@page{size:A4;margin:14mm}
@media print{body{background:#fff;font-size:11px;-webkit-print-color-adjust:exact;print-color-adjust:exact}main{max-width:none;padding:0}section{border:0;border-top:1px solid var(--border);border-radius:0;padding:12px 0}figure,.kpis,tr,.checks li{break-inside:avoid}h2,h3,h4,figcaption{break-after:avoid}.wrap{overflow:visible}thead{display:table-header-group}}
"#;

pub fn to_html(d: &Document) -> String {
    i18n::with(d.lang, || local(&page(d)).into_owned())
}

fn page(d: &Document) -> String {
    let mut o = String::new();
    let _ = write!(
        o,
        "<!DOCTYPE html>\n<html lang=\"{2}\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\n<title>{0}</title>\n<style>{CSS}</style>\n</head>\n<body>\n<main>\n<h1>{0}</h1>\n<p class=\"meta\">{1}</p>\n",
        escape(&d.title),
        tf!("Generado con StatAxis {} el {}", escape(&d.app_version), date_time(d.generated_at)),
        d.lang.code(),
    );
    if !d.notes.trim().is_empty() {
        let _ = writeln!(o, "<p class=\"note\">{}</p>", escape(d.notes.trim()));
    }
    for b in &d.blocks {
        match b {
            Block::Heading { text } => {
                let _ = writeln!(o, "<h2>{}</h2>", escape(text));
            }
            Block::Note { text } => {
                let _ = writeln!(o, "<p class=\"note\">{}</p>", escape(text));
            }
            Block::Result { record, comment } => result(&mut o, record, comment),
        }
    }
    if !d.datasets.is_empty() {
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

fn class(s: Status) -> &'static str {
    match s {
        Status::Ok => "ok",
        Status::Warn => "warn",
        Status::Violated => "violated",
    }
}

fn result(o: &mut String, r: &ResultRecord, comment: &str) {
    let a = &r.result;
    let _ = write!(o, "<section>\n<h3>{}</h3>\n<p class=\"meta\">{}<br>{}</p>\n", escape(&a.title), escape(&a.subtitle), escape(&provenance(r)));
    if !comment.trim().is_empty() {
        let _ = writeln!(o, "<p class=\"note\">{}</p>", escape(comment.trim()));
    }
    o.push_str("<div class=\"kpis\">");
    for m in &a.metrics {
        let _ = write!(o, "<div class=\"kpi\"><span>{}</span><b class=\"{}\">{}</b></div>", escape(&m.label), m.tone.map_or("", class), escape(&m.value.display(m.format)));
    }
    o.push_str("</div>\n");
    if !a.equation.is_empty() {
        let _ = write!(o, "<h4>{}</h4>\n<p>{}</p>\n", t!("Ecuación"), escape(&a.equation));
    }
    if !a.interpretation.is_empty() {
        let _ = write!(o, "<h4>{}</h4>\n<ul>", t!("Interpretación"));
        a.interpretation.iter().for_each(|t| {
            let _ = write!(o, "<li>{}</li>", escape(t));
        });
        o.push_str("</ul>\n");
    }
    if !a.assumptions.is_empty() {
        let _ = write!(o, "<h4>{}</h4>\n<ul class=\"checks\">", t!("Supuestos y comprobaciones"));
        for c in &a.assumptions {
            let _ = write!(o, "<li class=\"{}\"><b>{}: {}.</b> <span>{}</span></li>", class(c.status), escape(&c.name), status_label(c.status), escape(&c.explanation));
        }
        o.push_str("</ul>\n");
    }
    for c in &a.charts {
        let _ = writeln!(o, "<figure><figcaption>{}</figcaption>{}</figure>", escape(&c.title), render(c));
    }
    a.tables.iter().for_each(|t| table(o, t));
    o.push_str("</section>\n");
}

fn table(o: &mut String, t: &ResultTable) {
    let numeric: Vec<bool> = (0..t.columns.len()).map(|c| t.rows.iter().any(|r| matches!(r.get(c), Some(Cell::Num(_))))).collect();
    let n = |c: usize| if numeric.get(c) == Some(&true) { " class=\"n\"" } else { "" };
    let _ = write!(o, "<h4>{}</h4>\n<div class=\"wrap\"><table><thead><tr>", escape(&t.title));
    for (c, h) in t.columns.iter().enumerate() {
        let _ = write!(o, "<th{}>{}</th>", n(c), escape(&h.label));
    }
    o.push_str("</tr></thead><tbody>");
    for r in t.rows.iter().take(TABLE_ROWS) {
        o.push_str("<tr>");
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
