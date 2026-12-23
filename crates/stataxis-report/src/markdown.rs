use crate::outline::{captions, chart_key, heading, hidden, table_key, Caption};
use crate::{date_time, picture, slug, svg, provenance, status_label, Block, Document, TABLE_ROWS};
use stataxis_core::i18n::{self, local};
use stataxis_core::{t, tf, project::Part, Cell, ResultRecord, ResultTable};
use std::collections::BTreeMap;
use std::fmt::Write;

/// Escapes the characters that would break a table or start markup.
fn text(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in local(s).chars() {
        match c {
            '\\' | '|' | '*' | '_' | '`' | '<' | '>' | '[' | ']' | '#' => {
                o.push('\\');
                o.push(c);
            }
            '\n' | '\r' => o.push(' '),
            c => o.push(c),
        }
    }
    o
}

type Figures = Vec<(String, Vec<u8>)>;

/// The text and its figures, linked from `folder`. Without a folder the figures
/// are only named.
pub fn to_markdown(d: &Document, folder: Option<&str>) -> (String, Vec<(String, Vec<u8>)>) {
    i18n::with(d.lang, || {
        let mut figures = vec![];
        let text = page(d, folder, &mut figures);
        (local(&text).into_owned(), figures)
    })
}

fn figure(o: &mut String, c: &Caption, folder: Option<&str>, extension: &str, figures: &mut Figures, bytes: impl FnOnce() -> Option<Vec<u8>>) {
    if let (Some(folder), Some(bytes)) = (folder, folder.and_then(|_| bytes())) {
        // Written numbers may repeat, so the position makes the name unique.
        let name = format!("{:02}-{}.{extension}", figures.len() + 1, slug(&format!("{} {}", c.name(), c.number)));
        let _ = write!(o, "\n![{}](<{}/{name}>)\n", text(&c.label()), folder);
        figures.push((name, bytes));
    }
    let _ = write!(o, "\n**{}** {}\n", text(&c.label()), text(&c.title));
}

fn page(d: &Document, folder: Option<&str>, figures: &mut Figures) -> String {
    let mut o = format!("# {}\n\n", text(&d.title));
    if d.layout.cover {
        for t in [&d.layout.subtitle, &d.layout.authors, &d.layout.date] {
            let lines: Vec<String> = t.lines().map(str::trim).filter(|l| !l.is_empty()).map(text).collect();
            if !lines.is_empty() {
                let _ = write!(o, "{}\n\n", lines.join("  \n"));
            }
        }
    } else {
        let _ = writeln!(o, "{}", tf!("Generado con StatAxis {} el {}", d.app_version, date_time(d.generated_at)));
    }
    if !d.notes.trim().is_empty() {
        let _ = write!(o, "\n{}\n", d.notes.trim());
    }
    for (b, own) in d.blocks.iter().zip(captions(d)) {
        match b {
            Block::Heading { text: t, level } => {
                let _ = write!(o, "\n##{} {}\n", if *level > 1 { "#" } else { "" }, text(t));
            }
            Block::Note { text } => {
                let _ = write!(o, "\n{}\n", text.trim());
            }
            Block::Image { image_id, .. } => {
                if let (Some(i), Some(c)) = (d.image(image_id), own.get("image")) {
                    figure(&mut o, c, folder, picture::extension(i), figures, || Some(picture::bytes(i)));
                }
            }
            Block::Result { record, comment, parts } => result(&mut o, record, comment, parts, &own, d.layout.provenance, folder, figures),
        }
    }
    if d.layout.datasets && !d.datasets.is_empty() {
        let _ = write!(o, "\n## {}\n\n", t!("Datos utilizados"));
        for s in &d.datasets {
            let _ = writeln!(o, "- **{}** — {}", text(&s.name), text(s.source.path().unwrap_or(t!("Conjunto interno del proyecto"))));
            s.recipe.iter().for_each(|r| {
                let _ = writeln!(o, "  - {}", text(&r.describe()));
            });
        }
    }
    o
}

#[allow(clippy::too_many_arguments)]
fn result(o: &mut String, r: &ResultRecord, comment: &str, parts: &BTreeMap<String, Part>, own: &BTreeMap<String, Caption>, origin: bool, folder: Option<&str>, figures: &mut Figures) {
    let a = &r.result;
    let shown = |key: &str| !hidden(parts, key);
    o.push('\n');
    if let Some(title) = heading(a, parts) {
        let _ = write!(o, "### {}\n\n", text(&title));
        if !a.subtitle.is_empty() {
            let _ = write!(o, "{}\n\n", text(&a.subtitle));
        }
    }
    if origin {
        let _ = write!(o, "{}\n\n", text(&provenance(r)));
    }
    if !comment.trim().is_empty() {
        let _ = write!(o, "{}\n\n", comment.trim());
    }
    if shown("metrics") && !a.metrics.is_empty() {
        let _ = writeln!(o, "| {} | {} |\n| --- | ---: |", t!("Métrica"), t!("Valor"));
        for m in &a.metrics {
            let _ = writeln!(o, "| {} | {} |", text(&m.label), text(&m.value.display(m.format)));
        }
    }
    if shown("equation") && !a.equation.is_empty() {
        let _ = write!(o, "\n**{}**\n\n`{}`\n", t!("Ecuación"), stataxis_core::i18n::local(&a.equation));
    }
    if shown("interpretation") && !a.interpretation.is_empty() {
        let _ = write!(o, "\n**{}**\n\n", t!("Interpretación"));
        a.interpretation.iter().for_each(|t| {
            let _ = writeln!(o, "- {}", text(t));
        });
    }
    if shown("assumptions") && !a.assumptions.is_empty() {
        let _ = write!(o, "\n**{}**\n\n", t!("Supuestos y comprobaciones"));
        for c in &a.assumptions {
            let _ = writeln!(o, "- **{}: {}.** {}", text(&c.name), status_label(c.status), text(&c.explanation));
        }
    }
    for c in &a.charts {
        if let Some(caption) = own.get(&chart_key(&c.id)) {
            figure(o, caption, folder, "png", figures, || svg::png(c, 2.0).ok().map(|p| p.0));
        }
    }
    for t in &a.tables {
        if let Some(caption) = own.get(&table_key(&t.id)) {
            table(o, t, caption);
        }
    }
}

fn table(o: &mut String, t: &ResultTable, c: &Caption) {
    let _ = write!(o, "\n**{}** {}\n\n|", text(&c.label()), text(&c.title));
    t.columns.iter().for_each(|c| {
        let _ = write!(o, " {} |", text(&c.label));
    });
    o.push_str("\n|");
    for c in 0..t.columns.len() {
        o.push_str(if t.rows.iter().any(|r| matches!(r.get(c), Some(Cell::Num(_)))) { " ---: |" } else { " --- |" });
    }
    for (i, r) in t.rows.iter().take(TABLE_ROWS).enumerate() {
        let bold = if t.strong.contains(&i) { "**" } else { "" };
        o.push_str("\n|");
        for (c, v) in r.iter().enumerate() {
            let v = text(&v.display(t.columns.get(c).map(|c| c.format).unwrap_or_default()));
            let bold = if v.trim().is_empty() { "" } else { bold };
            let _ = write!(o, " {bold}{v}{bold} |");
        }
    }
    o.push('\n');
    if t.rows.len() > TABLE_ROWS {
        let _ = writeln!(o, "\n{}", tf!("Se muestran {} de {} filas.", TABLE_ROWS, t.rows.len()));
    }
}
