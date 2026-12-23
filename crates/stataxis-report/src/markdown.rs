use crate::{date_time, provenance, status_label, Block, Document, TABLE_ROWS};
use stataxis_core::i18n::{self, local};
use stataxis_core::{t, tf, Cell, ResultRecord, ResultTable};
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

pub fn to_markdown(d: &Document) -> String {
    i18n::with(d.lang, || local(&page(d)).into_owned())
}

fn page(d: &Document) -> String {
    let mut o = format!("# {}\n\n{}\n", text(&d.title), tf!("Generado con StatAxis {} el {}", d.app_version, date_time(d.generated_at)));
    if !d.notes.trim().is_empty() {
        let _ = write!(o, "\n{}\n", d.notes.trim());
    }
    for b in &d.blocks {
        let _ = match b {
            Block::Heading { text: t } => write!(o, "\n## {}\n", text(t)),
            Block::Note { text } => write!(o, "\n{}\n", text.trim()),
            Block::Result { record, comment } => {
                result(&mut o, record, comment);
                Ok(())
            }
        };
    }
    if !d.datasets.is_empty() {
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

fn result(o: &mut String, r: &ResultRecord, comment: &str) {
    let a = &r.result;
    let _ = write!(o, "\n### {}\n\n", text(&a.title));
    if !a.subtitle.is_empty() {
        let _ = write!(o, "{}\n\n", text(&a.subtitle));
    }
    let _ = write!(o, "{}\n\n", text(&provenance(r)));
    if !comment.trim().is_empty() {
        let _ = write!(o, "{}\n\n", comment.trim());
    }
    if !a.metrics.is_empty() {
        let _ = writeln!(o, "| {} | {} |\n| --- | ---: |", t!("Métrica"), t!("Valor"));
        for m in &a.metrics {
            let _ = writeln!(o, "| {} | {} |", text(&m.label), text(&m.value.display(m.format)));
        }
    }
    if !a.equation.is_empty() {
        let _ = write!(o, "\n**{}**\n\n`{}`\n", t!("Ecuación"), stataxis_core::i18n::local(&a.equation));
    }
    if !a.interpretation.is_empty() {
        let _ = write!(o, "\n**{}**\n\n", t!("Interpretación"));
        a.interpretation.iter().for_each(|t| {
            let _ = writeln!(o, "- {}", text(t));
        });
    }
    if !a.assumptions.is_empty() {
        let _ = write!(o, "\n**{}**\n\n", t!("Supuestos y comprobaciones"));
        for c in &a.assumptions {
            let _ = writeln!(o, "- **{}: {}.** {}", text(&c.name), status_label(c.status), text(&c.explanation));
        }
    }
    a.tables.iter().for_each(|t| table(o, t));
}

fn table(o: &mut String, t: &ResultTable) {
    let _ = write!(o, "\n**{}**\n\n|", text(&t.title));
    t.columns.iter().for_each(|c| {
        let _ = write!(o, " {} |", text(&c.label));
    });
    o.push_str("\n|");
    for c in 0..t.columns.len() {
        o.push_str(if t.rows.iter().any(|r| matches!(r.get(c), Some(Cell::Num(_)))) { " ---: |" } else { " --- |" });
    }
    for r in t.rows.iter().take(TABLE_ROWS) {
        o.push_str("\n|");
        for (c, v) in r.iter().enumerate() {
            let _ = write!(o, " {} |", text(&v.display(t.columns.get(c).map(|c| c.format).unwrap_or_default())));
        }
    }
    o.push('\n');
    if t.rows.len() > TABLE_ROWS {
        let _ = writeln!(o, "\n{}", tf!("Se muestran {} de {} filas.", TABLE_ROWS, t.rows.len()));
    }
}
