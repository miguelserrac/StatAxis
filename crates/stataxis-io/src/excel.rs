//! Excel and OpenDocument spreadsheets.

use stataxis_core::{t, tf};
use crate::polars_err;
use calamine::{open_workbook_auto, Data, DataType as _, Reader};
use polars::prelude::*;
use stataxis_core::{Result, StatError};

pub fn sheets(path: &str) -> Result<Vec<String>> {
    Ok(open_workbook_auto(path).map_err(|e| StatError::io(path, e))?.sheet_names())
}

/// Parses `B2:F200` into zero-based `(row, column)` corners.
pub fn parse_range(text: &str) -> Result<((u32, u32), (u32, u32))> {
    let bad = || StatError::invalid(tf!("Rango «{}» no válido; usa el formato B2:F200.", text));
    let cell = |s: &str| -> Option<(u32, u32)> {
        let s = s.trim().replace('$', "").to_ascii_uppercase();
        let split = s.find(|c: char| c.is_ascii_digit())?;
        let (letters, digits) = s.split_at(split);
        if letters.is_empty() || letters.len() > 3 || !letters.bytes().all(|b| b.is_ascii_uppercase()) {
            return None;
        }
        let col = letters.bytes().fold(0u32, |a, b| a * 26 + u32::from(b - b'A') + 1) - 1;
        let row: u32 = digits.parse().ok()?;
        (row > 0).then(|| (row - 1, col))
    };
    let (a, b) = text.split_once(':').ok_or_else(bad)?;
    let (a, b) = (cell(a).ok_or_else(bad)?, cell(b).ok_or_else(bad)?);
    Ok(((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1))))
}

pub fn load(path: &str, sheet: Option<&str>, range: Option<&str>) -> Result<DataFrame> {
    let mut book = open_workbook_auto(path).map_err(|e| StatError::io(path, e))?;
    let names = book.sheet_names();
    let sheet = match sheet {
        Some(s) if names.iter().any(|n| n == s) => s.to_string(),
        Some(s) => return Err(StatError::NotFound(tf!("la hoja «{}»", s))),
        None => names.first().cloned().ok_or_else(|| StatError::invalid(t!("El libro no tiene hojas.")))?,
    };
    let mut cells = book.worksheet_range(&sheet).map_err(|e| StatError::io(path, e))?;
    if let Some(r) = range {
        let (from, to) = parse_range(r)?;
        // Limits the requested range to the area in use.
        let end = cells.end().unwrap_or(from);
        cells = cells.range(from, (to.0.min(end.0).max(from.0), to.1.min(end.1).max(from.1)));
    }
    let rows: Vec<&[Data]> = cells.rows().filter(|r| r.iter().any(|c| *c != Data::Empty)).collect();
    if rows.len() < 2 {
        return Err(StatError::invalid(tf!("La hoja «{}» no contiene una tabla con cabecera y datos.", sheet)));
    }
    let mut used = std::collections::HashSet::new();
    let mut columns = Vec::new();
    for j in 0..rows[0].len() {
        if rows.iter().all(|r| r[j] == Data::Empty) {
            continue;
        }
        let base = match rows[0][j].to_string().trim() {
            "" => format!("columna_{}", j + 1),
            s => s.to_string(),
        };
        let mut name = base.clone();
        let mut k = 2;
        while !used.insert(name.clone()) {
            name = format!("{base}_{k}");
            k += 1;
        }
        let data: Vec<&Data> = rows[1..].iter().map(|r| &r[j]).collect();
        columns.push(build(&name, &data)?.into());
    }
    DataFrame::new(rows.len() - 1, columns).map_err(polars_err)
}

fn epoch_ms(d: &Data) -> Option<i64> {
    d.as_datetime().map(|t| t.and_utc().timestamp_millis())
}

fn build(name: &str, data: &[&Data]) -> Result<Series> {
    let present: Vec<&&Data> = data.iter().filter(|d| !matches!(d, Data::Empty | Data::Error(_))).collect();
    let all = |f: fn(&Data) -> bool| !present.is_empty() && present.iter().all(|d| f(d));
    let name: PlSmallStr = name.into();
    if all(|d| matches!(d, Data::Int(_) | Data::Float(_))) {
        let v: Vec<Option<f64>> = data.iter().map(|d| if matches!(d, Data::Error(_)) { None } else { d.as_f64() }).collect();
        if v.iter().flatten().all(|x| x.fract() == 0.0 && x.abs() < 9e15) {
            return Ok(Series::new(name, v.iter().map(|x| x.map(|x| x as i64)).collect::<Vec<_>>()));
        }
        return Ok(Series::new(name, v));
    }
    if all(|d| matches!(d, Data::Bool(_))) {
        return Ok(Series::new(name, data.iter().map(|d| d.get_bool()).collect::<Vec<_>>()));
    }
    if all(|d| matches!(d, Data::DateTime(_) | Data::DateTimeIso(_)) && epoch_ms(d).is_some()) {
        let v: Vec<Option<i64>> = data.iter().map(|d| epoch_ms(d)).collect();
        let midnight = v.iter().flatten().all(|ms| ms % 86_400_000 == 0);
        let s = Series::new(name, v)
            .cast(&DataType::Datetime(TimeUnit::Milliseconds, None))
            .map_err(polars_err)?;
        return if midnight { s.cast(&DataType::Date).map_err(polars_err) } else { Ok(s) };
    }
    let v: Vec<Option<String>> = data
        .iter()
        .map(|d| match d {
            Data::Empty | Data::Error(_) => None,
            d => epoch_ms(d)
                .filter(|_| matches!(d, Data::DateTime(_)))
                .map(stataxis_core::table::iso_date)
                .or_else(|| Some(d.to_string())),
        })
        .collect();
    Ok(Series::new(name, v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::{kind_of, page, ColumnKind};

    #[test]
    fn reads_sheets_ranges_and_types() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.xlsx").display().to_string();
        let mut wb = rust_xlsxwriter::Workbook::new();
        wb.add_worksheet().set_name("vacía").unwrap();
        let ws = wb.add_worksheet();
        ws.set_name("datos").unwrap();
        for (c, h) in ["nombre", "valor", "fecha", "valor"].iter().enumerate() {
            ws.write(1, c as u16 + 1, *h).unwrap();
        }
        let fmt = rust_xlsxwriter::Format::new().set_num_format("yyyy-mm-dd");
        for r in 0..3u32 {
            ws.write(r + 2, 1, format!("n{r}")).unwrap();
            ws.write(r + 2, 2, f64::from(r) + 0.5).unwrap();
            let d = rust_xlsxwriter::ExcelDateTime::from_ymd(2024, 1, r as u8 + 1).unwrap();
            ws.write_with_format(r + 2, 3, &d, &fmt).unwrap();
            ws.write(r + 2, 4, r).unwrap();
        }
        wb.save(&path).unwrap();
        assert_eq!(sheets(&path).unwrap(), ["vacía", "datos"]);
        let df = load(&path, Some("datos"), None).unwrap();
        assert_eq!(df.shape(), (3, 4));
        assert_eq!(kind_of(df.column("fecha").unwrap().dtype()), ColumnKind::Date);
        assert_eq!(kind_of(df.column("valor_2").unwrap().dtype()), ColumnKind::Integer);
        assert_eq!(page(&df, 2, 1).unwrap()[0][2], "2024-01-03");
        let part = load(&path, Some("datos"), Some("B2:C4")).unwrap();
        assert_eq!(part.shape(), (2, 2));
        assert!(load(&path, None, None).is_err());
        assert!(load(&path, Some("otra"), None).is_err());
    }

    #[test]
    fn range_syntax() {
        assert_eq!(parse_range("B2:$AA$10").unwrap(), ((1, 1), (9, 26)));
        for bad in ["B2", "2B:C3", "A0:B2", ":", "ABCD1:B2"] {
            assert!(parse_range(bad).is_err(), "{bad}");
        }
    }
}
