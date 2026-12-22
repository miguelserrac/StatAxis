//! Writes a table to CSV or XLSX.

use crate::convert::{kind_of, to_epoch_ms, to_f64, to_strings, ColumnKind};
use polars::prelude::*;
use rust_xlsxwriter::{Format, Workbook, XlsxError};
use stataxis_core::i18n::{local, Lang};
use stataxis_core::{t, tf, Result, StatError};
use std::io::{BufWriter, Write};
use std::path::Path;

const CHUNK: usize = 50_000;
const SHEET_ROWS: usize = 1_048_575;

/// Spanish spreadsheets expect semicolons and decimal commas; the mark at the
/// beginning tells them that the text is UTF-8.
pub fn csv(df: &DataFrame, path: &Path, lang: Lang) -> Result<()> {
    let fail = |e: std::io::Error| StatError::io(path.display().to_string(), e);
    let (separator, decimal) = if lang == Lang::Es { (';', ',') } else { (',', '.') };
    let quoted = |s: &str| if s.contains([separator, '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() };
    let mut out = BufWriter::new(std::fs::File::create(path).map_err(fail)?);
    out.write_all("\u{feff}".as_bytes()).map_err(fail)?;
    let line = |out: &mut BufWriter<std::fs::File>, cells: Vec<String>| {
        out.write_all(cells.join(&separator.to_string()).as_bytes()).and_then(|()| out.write_all(b"\r\n")).map_err(fail)
    };
    line(&mut out, df.get_column_names().iter().map(|n| quoted(n)).collect())?;
    for start in (0..df.height()).step_by(CHUNK) {
        let part = df.slice(start as i64, CHUNK);
        let columns: Vec<Vec<String>> = part
            .columns()
            .iter()
            .map(|c| {
                let s = c.as_materialized_series();
                Ok(match kind_of(s.dtype()) {
                    ColumnKind::Number => to_f64(s)?.iter().map(|x| if x.is_finite() { x.to_string().replace('.', &decimal.to_string()) } else { String::new() }).collect(),
                    _ => to_strings(s)?.into_iter().map(|x| x.map_or_else(String::new, |x| quoted(&local(&x)))).collect(),
                })
            })
            .collect::<Result<_>>()?;
        for r in 0..part.height() {
            line(&mut out, columns.iter().map(|c| c[r].clone()).collect())?;
        }
    }
    out.flush().map_err(fail)
}

pub fn xlsx(df: &DataFrame, name: &str, path: &Path) -> Result<()> {
    if df.height() > SHEET_ROWS || df.width() > 16_384 {
        return Err(StatError::invalid(tf!("Una hoja de Excel admite {} filas de datos y la tabla tiene {}. Expórtala a CSV.", SHEET_ROWS, df.height())));
    }
    let fail = |e: XlsxError| StatError::io(path.display().to_string(), e);
    let mut book = Workbook::new();
    let (bold, date, time) = (Format::new().set_bold(), Format::new().set_num_format("yyyy-mm-dd"), Format::new().set_num_format("yyyy-mm-dd hh:mm:ss"));
    let sheet = book.add_worksheet();
    let title: String = name.chars().filter(|c| !"[]:*?/\\'".contains(*c)).take(31).collect();
    sheet.set_name(if title.trim().is_empty() { local(t!("Datos")).into_owned() } else { title }).map_err(fail)?;
    sheet.set_freeze_panes(1, 0).map_err(fail)?;
    for (c, column) in df.columns().iter().enumerate() {
        let c = c as u16;
        let s = column.as_materialized_series();
        sheet.write_string_with_format(0, c, s.name().as_str(), &bold).map_err(fail)?;
        match kind_of(s.dtype()) {
            ColumnKind::Number | ColumnKind::Integer => {
                for (r, v) in to_f64(s)?.into_iter().enumerate().filter(|(_, v)| v.is_finite()) {
                    sheet.write_number(r as u32 + 1, c, v).map_err(fail)?;
                }
            }
            ColumnKind::Date => {
                let v = to_epoch_ms(s)?;
                let format = if v.iter().flatten().all(|ms| ms % 86_400_000 == 0) { &date } else { &time };
                sheet.set_column_width(c, 19).map_err(fail)?;
                for (r, ms) in v.iter().enumerate().filter_map(|(r, v)| v.map(|v| (r, v))) {
                    // Days since the origin of the dates of Excel.
                    sheet.write_number_with_format(r as u32 + 1, c, ms as f64 / 86_400_000.0 + 25_569.0, format).map_err(fail)?;
                }
            }
            ColumnKind::Boolean => {
                for (r, v) in s.bool().map_err(crate::polars_err)?.iter().enumerate() {
                    if let Some(v) = v {
                        sheet.write_boolean(r as u32 + 1, c, v).map_err(fail)?;
                    }
                }
            }
            ColumnKind::Text => {
                for (r, v) in to_strings(s)?.iter().enumerate().filter_map(|(r, v)| v.as_ref().map(|v| (r, v))) {
                    sheet.write_string(r as u32 + 1, c, v).map_err(fail)?;
                }
            }
        }
    }
    book.save(path).map_err(fail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::page;
    use crate::load::load;
    use stataxis_core::DataSource;

    #[test]
    fn written_files_are_read_back() {
        let d = df!["n" => [Some(1.5), None, Some(-1234.25)], "t" => ["a;b", "c\"d", "e,f"], "f" => ["2024-01-31", "2024-02-01", "2024-12-31"]].unwrap();
        let d = crate::formula::derive(&d, "f", "fecha(f)").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let none = |_: &str| -> Result<DataFrame> { unreachable!() };
        for lang in [Lang::Es, Lang::En] {
            let p = dir.path().join("a.csv");
            csv(&d, &p, lang).unwrap();
            let back = load(&DataSource::Csv { path: p.to_string_lossy().into(), delimiter: None, has_header: true }, &none).unwrap();
            assert_eq!(page(&back, 0, 9).unwrap(), page(&d, 0, 9).unwrap());
        }
        let p = dir.path().join("a.xlsx");
        xlsx(&d, "ventas/2024", &p).unwrap();
        let back = load(&DataSource::Excel { path: p.to_string_lossy().into(), sheet: None, range: None }, &none).unwrap();
        assert_eq!(page(&back, 0, 9).unwrap(), page(&d, 0, 9).unwrap());
    }
}
