use crate::outline::{captions, chart_key, heading, hidden, table_key, Caption};
use crate::{date_time, picture, provenance, status_label, svg, Block, Document};
use rust_xlsxwriter::{Color, DocProperties, Format, Image, Workbook, Worksheet, XlsxError};
use stataxis_core::i18n::{self, local};
use stataxis_core::{t, tf, project::Part, Cell, NumberFormat, Result, ResultRecord, StatError};
use std::collections::{BTreeMap, HashSet};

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
        NumberFormat::Auto | NumberFormat::Fine if v.fract() == 0.0 && v.abs() < 1e12 => "#,##0",
        NumberFormat::Auto if v.abs() >= 1e12 || v.abs() < 1e-4 => "0.000E+00",
        NumberFormat::Auto => "#,##0.0000",
        NumberFormat::Fine => "#,##0.000000",
    })
}

fn put(s: &mut Worksheet, r: u32, c: u16, v: &Cell, f: NumberFormat, bold: bool) -> std::result::Result<(), XlsxError> {
    match v {
        Cell::Null => {}
        Cell::Bool(b) => {
            s.write(r, c, clip(if *b { t!("Sí") } else { t!("No") }))?;
        }
        Cell::Num(n) => {
            let format = number(f, *n);
            s.write_with_format(r, c, *n, &if bold { format.set_bold() } else { format })?;
        }
        // `write_string` never interprets the text as a formula.
        Cell::Text(t) => {
            s.write_string_with_format(r, c, clip(t), &if bold { Format::new().set_bold() } else { Format::new() })?;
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
    book.set_properties(&DocProperties::new().set_title(clip(&d.title)).set_author(clip(&d.layout.authors.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(", "))).set_comment(clip(t!("Informe de StatAxis"))));
    let mut used = HashSet::new();
    let index = book.add_worksheet();
    index.set_name(sheet_name(t!("Informe"), &mut used))?;
    index.set_column_width(0, 100)?;
    index.write_with_format(0, 0, clip(&d.title), &st.title)?;
    index.write_with_format(1, 0, clip(&tf!("Generado con StatAxis {} el {}", d.app_version, date_time(d.generated_at))), &st.muted)?;
    let mut row = 3;
    if d.layout.cover {
        for line in [&d.layout.subtitle, &d.layout.authors, &d.layout.date].into_iter().flat_map(|t| t.lines()).filter(|l| !l.trim().is_empty()) {
            index.write_string(row, 0, clip(line.trim()))?;
            row += 1;
        }
        row += 1;
    }
    if !d.notes.trim().is_empty() {
        index.write_with_format(row, 0, clip(d.notes.trim()), &st.wrap)?;
        row += 2;
    }
    let mut sheets = Vec::new();
    for (b, own) in d.blocks.iter().zip(captions(d)) {
        match b {
            Block::Heading { text, .. } => {
                index.write_with_format(row, 0, clip(text), &st.strong)?;
            }
            Block::Note { text } => {
                index.write_with_format(row, 0, clip(text), &st.wrap)?;
            }
            Block::Image { image_id, .. } => {
                if let (Some(i), Some(c)) = (d.image(image_id), own.get("image")) {
                    index.write_string(row, 0, clip(&format!("{} {}", c.label(), c.title)))?;
                    row += 1 + drawing(index, row + 1, 0, &picture::bytes(i), 600.0)?;
                }
            }
            Block::Result { record, comment, parts } => {
                let title = heading(&record.result, parts).unwrap_or_else(|| record.result.title.clone());
                let name = sheet_name(&title, &mut used);
                let url = format!("internal:'{name}'!A1");
                index.write_url_with_text(row, 0, url.as_str(), clip(&title))?;
                sheets.push((record, comment, parts, own, title, name));
            }
        }
        row += 1;
    }
    for (r, comment, parts, own, title, name) in sheets {
        let s = book.add_worksheet();
        s.set_name(&name)?;
        result(s, r, comment, parts, &own, &title, &st)?;
    }
    book.save_to_buffer()
}

/// Places a picture and returns the rows that it covers.
fn drawing(s: &mut Worksheet, row: u32, col: u16, bytes: &[u8], width: f64) -> std::result::Result<u32, XlsxError> {
    let image = Image::new_from_buffer(bytes)?;
    let scale = width / image.width().max(1.0);
    let height = image.height() * scale;
    s.insert_image(row, col, &image.set_scale_width(scale).set_scale_height(scale))?;
    Ok((height / 20.0).ceil() as u32 + 1)
}

fn result(s: &mut Worksheet, r: &ResultRecord, comment: &str, parts: &BTreeMap<String, Part>, own: &BTreeMap<String, Caption>, title: &str, st: &Styles) -> std::result::Result<(), XlsxError> {
    let a = &r.result;
    s.set_column_width(0, 34)?;
    for c in 1..12 {
        s.set_column_width(c, 17)?;
    }
    let shown = |key: &str| !hidden(parts, key);
    s.write_with_format(0, 0, clip(title), &st.title)?;
    s.write_with_format(1, 0, clip(&a.subtitle), &st.muted)?;
    s.write_with_format(2, 0, clip(&provenance(r)), &st.muted)?;
    let mut row = 4;
    if !comment.trim().is_empty() {
        s.write_string(row, 0, clip(comment.trim()))?;
        row += 2;
    }
    for m in a.metrics.iter().filter(|_| shown("metrics")) {
        s.write_with_format(row, 0, clip(&m.label), &st.strong)?;
        put(s, row, 1, &m.value, m.format, false)?;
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
    lines(t!("Ecuación"), Some(a.equation.clone()).filter(|e| shown("equation") && !e.is_empty()).into_iter().collect())?;
    lines(t!("Interpretación"), if shown("interpretation") { a.interpretation.clone() } else { vec![] })?;
    lines(t!("Supuestos y comprobaciones"), a.assumptions.iter().filter(|_| shown("assumptions")).map(|c| format!("{}: {}. {}", c.name, status_label(c.status), c.explanation)).collect())?;
    for t in &a.tables {
        let Some(caption) = own.get(&table_key(&t.id)) else { continue };
        // Sheets hold 1.048.576 rows; what does not fit is reported.
        let room = 1_048_570u32.saturating_sub(row) as usize;
        row += 1;
        s.write_with_format(row, 0, clip(&format!("{} {}", caption.label(), caption.title)), &st.strong)?;
        row += 1;
        for (c, h) in t.columns.iter().enumerate() {
            s.write_with_format(row, c as u16, clip(&h.label), &st.header)?;
        }
        for (i, line) in t.rows.iter().take(room).enumerate() {
            row += 1;
            for (c, v) in line.iter().enumerate() {
                put(s, row, c as u16, v, t.columns.get(c).map(|c| c.format).unwrap_or_default(), t.strong.contains(&i))?;
            }
        }
        row += 1;
        if t.rows.len() > room {
            s.write_with_format(row, 0, clip(&tf!("Se incluyen {} de {} filas.", room, t.rows.len())), &st.muted)?;
            row += 1;
        }
    }
    // The figures go to the right of the widest table.
    let col = a.tables.iter().map(|t| t.columns.len()).max().unwrap_or(0).max(2) as u16 + 1;
    let mut row = 4;
    for c in &a.charts {
        let Some(caption) = own.get(&chart_key(&c.id)) else { continue };
        if let Ok((bytes, ..)) = svg::png(c, 2.0) {
            s.write_with_format(row, col, clip(&format!("{} {}", caption.label(), caption.title)), &st.strong)?;
            row += 1 + drawing(s, row + 1, col, &bytes, 560.0)?;
        }
    }
    Ok(())
}
