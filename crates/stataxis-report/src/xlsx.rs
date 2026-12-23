use crate::{date_time, provenance, status_label, Block, Document};
use rust_xlsxwriter::{Color, DocProperties, Format, Workbook, Worksheet, XlsxError};
use stataxis_core::i18n::{self, local};
use stataxis_core::{t, tf, Cell, NumberFormat, Result, ResultRecord, StatError};
use std::collections::HashSet;

struct Styles {
    title: Format,
    header: Format,
    strong: Format,
    muted: Format,
    wrap: Format,
}

fn number(f: NumberFormat, v: f64) -> Format {
    Format::new().set_num_format(match f {
        NumberFormat::Integer => "#,##0",
        NumberFormat::Percent => "0.00%",
        NumberFormat::PValue => "0.0000",
        NumberFormat::Money => "#,##0.00",
        NumberFormat::Auto if v.fract() == 0.0 && v.abs() < 1e12 => "#,##0",
        NumberFormat::Auto if v.abs() >= 1e12 || v.abs() < 1e-4 => "0.000E+00",
        NumberFormat::Auto => "#,##0.0000",
    })
}

fn put(s: &mut Worksheet, r: u32, c: u16, v: &Cell, f: NumberFormat) -> std::result::Result<(), XlsxError> {
    match v {
        Cell::Null => {}
        Cell::Bool(b) => {
            s.write(r, c, clip(if *b { t!("Sí") } else { t!("No") }))?;
        }
        Cell::Num(n) => {
            s.write_with_format(r, c, *n, &number(f, *n))?;
        }
        // `write_string` never interprets the text as a formula.
        Cell::Text(t) => {
            s.write_string(r, c, clip(t))?;
        }
    }
    Ok(())
}

/// Excel rejects texts above 32.767 characters.
fn clip(t: &str) -> String {
    local(t).chars().take(32_000).collect()
}

/// Valid and unique sheet name (31 characters, no reserved symbols).
fn sheet_name(title: &str, used: &mut HashSet<String>) -> String {
    let clean: String = local(title).chars().map(|c| if "[]:*?/\\'".contains(c) || c.is_control() { ' ' } else { c }).collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean = if clean.is_empty() { local(t!("Resultado")).into_owned() } else { clean };
    for i in 1.. {
        let suffix = if i == 1 { String::new() } else { format!(" {i}") };
        let name: String = clean.chars().take(31 - suffix.len()).chain(suffix.chars()).collect();
        if used.insert(name.to_lowercase()) {
            return name;
        }
    }
    clean
}

pub fn to_xlsx(d: &Document) -> Result<Vec<u8>> {
    i18n::with(d.lang, || build(d)).map_err(|e| StatError::Internal(tf!("no se pudo crear el libro de Excel: {}", e)))
}

fn build(d: &Document) -> std::result::Result<Vec<u8>, XlsxError> {
    let st = Styles {
        title: Format::new().set_bold().set_font_size(14),
        header: Format::new().set_bold().set_background_color(Color::RGB(0xF5F6F8)).set_border_bottom(rust_xlsxwriter::FormatBorder::Thin).set_border_color(Color::RGB(0xDDE1E7)),
        strong: Format::new().set_bold(),
        muted: Format::new().set_font_color(Color::RGB(0x6B7280)),
        wrap: Format::new().set_text_wrap().set_align(rust_xlsxwriter::FormatAlign::Top),
    };
    let mut book = Workbook::new();
    book.set_properties(&DocProperties::new().set_title(clip(&d.title)).set_comment(clip(t!("Informe de StatAxis"))));
    let mut used = HashSet::new();
    let index = book.add_worksheet();
    index.set_name(sheet_name(t!("Informe"), &mut used))?;
    index.set_column_width(0, 100)?;
    index.write_with_format(0, 0, clip(&d.title), &st.title)?;
    index.write_with_format(1, 0, clip(&tf!("Generado con StatAxis {} el {}", d.app_version, date_time(d.generated_at))), &st.muted)?;
    let mut row = 3;
    if !d.notes.trim().is_empty() {
        index.write_with_format(row, 0, clip(d.notes.trim()), &st.wrap)?;
        row += 2;
    }
    let mut sheets: Vec<(&ResultRecord, &str, String)> = Vec::new();
    for b in &d.blocks {
        match b {
            Block::Heading { text } => {
                index.write_with_format(row, 0, clip(text), &st.strong)?;
            }
            Block::Note { text } => {
                index.write_with_format(row, 0, clip(text), &st.wrap)?;
            }
            Block::Result { record, comment } => {
                let name = sheet_name(&record.result.title, &mut used);
                let url = format!("internal:'{name}'!A1");
                index.write_url_with_text(row, 0, url.as_str(), clip(&record.result.title))?;
                sheets.push((record, comment, name));
            }
        }
        row += 1;
    }
    for (r, comment, name) in sheets {
        let s = book.add_worksheet();
        s.set_name(&name)?;
        result(s, r, comment, &st)?;
    }
    book.save_to_buffer()
}

fn result(s: &mut Worksheet, r: &ResultRecord, comment: &str, st: &Styles) -> std::result::Result<(), XlsxError> {
    let a = &r.result;
    s.set_column_width(0, 34)?;
    for c in 1..12 {
        s.set_column_width(c, 17)?;
    }
    s.write_with_format(0, 0, clip(&a.title), &st.title)?;
    s.write_with_format(1, 0, clip(&a.subtitle), &st.muted)?;
    s.write_with_format(2, 0, clip(&provenance(r)), &st.muted)?;
    let mut row = 4;
    if !comment.trim().is_empty() {
        s.write_string(row, 0, clip(comment.trim()))?;
        row += 2;
    }
    for m in &a.metrics {
        s.write_with_format(row, 0, clip(&m.label), &st.strong)?;
        put(s, row, 1, &m.value, m.format)?;
        row += 1;
    }
    let mut lines = |title: &str, items: Vec<String>| -> std::result::Result<(), XlsxError> {
        if !items.is_empty() {
            row += 1;
            s.write_with_format(row, 0, clip(title), &st.header)?;
            for i in items {
                row += 1;
                s.write_string(row, 0, clip(&i))?;
            }
            row += 1;
        }
        Ok(())
    };
    lines(t!("Ecuación"), Some(a.equation.clone()).filter(|e| !e.is_empty()).into_iter().collect())?;
    lines(t!("Interpretación"), a.interpretation.clone())?;
    lines(t!("Supuestos y comprobaciones"), a.assumptions.iter().map(|c| format!("{}: {}. {}", c.name, status_label(c.status), c.explanation)).collect())?;
    for t in &a.tables {
        // Sheets hold 1.048.576 rows; what does not fit is reported.
        let room = 1_048_570u32.saturating_sub(row) as usize;
        row += 1;
        s.write_with_format(row, 0, clip(&t.title), &st.strong)?;
        row += 1;
        for (c, h) in t.columns.iter().enumerate() {
            s.write_with_format(row, c as u16, clip(&h.label), &st.header)?;
        }
        for line in t.rows.iter().take(room) {
            row += 1;
            for (c, v) in line.iter().enumerate() {
                put(s, row, c as u16, v, t.columns.get(c).map(|c| c.format).unwrap_or_default())?;
            }
        }
        row += 1;
        if t.rows.len() > room {
            s.write_with_format(row, 0, clip(&tf!("Se incluyen {} de {} filas.", room, t.rows.len())), &st.muted)?;
            row += 1;
        }
    }
    Ok(())
}
