//! Reads any supported source into a Polars frame.

use stataxis_core::t;
use crate::{datasets, excel, join, polars_err, sqlite};
use polars::prelude::*;
use stataxis_core::{DataSource, Result, StatError};
use std::io::{Cursor, Read};
use std::path::Path;

const SNIFF_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct CsvFormat {
    pub delimiter: u8,
    pub encoding: &'static str,
    pub decimal_comma: bool,
}

/// Loads a source. `resolve` provides the datasets referenced by a join.
pub fn load(source: &DataSource, resolve: &dyn Fn(&str) -> Result<DataFrame>) -> Result<DataFrame> {
    let df = match source {
        DataSource::Csv { path, delimiter, has_header } => load_csv(path, *delimiter, *has_header)?,
        DataSource::Parquet { path } => {
            check_file(path)?;
            let lf = LazyFrame::scan_parquet(path.as_str().into(), ScanArgsParquet::default()).map_err(polars_err)?;
            collect_streaming(lf)?
        }
        DataSource::Excel { path, sheet, range } => {
            check_file(path)?;
            excel::load(path, sheet.as_deref(), range.as_deref())?
        }
        DataSource::Sqlite { path, table, query } => {
            check_file(path)?;
            sqlite::load(path, table.as_deref(), query.as_deref())?
        }
        DataSource::Table { .. } => return Err(StatError::NotFound(t!("los datos de la tabla en el archivo del proyecto").into())),
        DataSource::Sample { name, seed } => datasets::generate(name, *seed)?,
        DataSource::Join { left, right, spec } => join::join(&resolve(left)?, &resolve(right)?, spec)?,
    };
    if df.width() == 0 || df.height() == 0 {
        return Err(StatError::invalid(t!("El origen no contiene filas de datos.")));
    }
    normalize(df)
}

fn check_file(path: &str) -> Result<()> {
    let p = Path::new(path);
    if p.is_file() {
        Ok(())
    } else {
        Err(StatError::io(path, t!("el archivo no existe o no es un archivo")))
    }
}

/// A plan without sinks always yields a single frame.
pub(crate) fn collect_streaming(lf: LazyFrame) -> Result<DataFrame> {
    let result = lf.collect_with_engine(Engine::Streaming).map_err(polars_err)?;
    Ok(result.unwrap_single())
}

/// Maps every column to one of the supported logical types.
fn normalize(mut df: DataFrame) -> Result<DataFrame> {
    let casts: Vec<(usize, DataType)> = df
        .columns()
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let target = match c.dtype() {
                DataType::Int64 | DataType::Float64 | DataType::String | DataType::Boolean | DataType::Date => return None,
                DataType::Datetime(TimeUnit::Milliseconds, None) => return None,
                DataType::Datetime(_, _) => DataType::Datetime(TimeUnit::Milliseconds, None),
                d if d.is_integer() => DataType::Int64,
                d if d.is_primitive_numeric() => DataType::Float64,
                _ => DataType::String,
            };
            Some((i, target))
        })
        .collect();
    for (i, target) in casts {
        let c = df.columns()[i].cast(&target).map_err(polars_err)?;
        df.replace_column(i, c).map_err(polars_err)?;
    }
    df.rechunk_mut();
    Ok(df)
}

/// Detects delimiter, encoding and decimal separator from the first bytes.
pub fn sniff_csv(sample: &[u8]) -> CsvFormat {
    let encoding = if sample.starts_with(&[0xFF, 0xFE]) {
        "UTF-16LE"
    } else if sample.starts_with(&[0xFE, 0xFF]) {
        "UTF-16BE"
    } else {
        match std::str::from_utf8(sample) {
            Ok(_) => "UTF-8",
            // A sample cut in the middle of a character is still UTF-8.
            Err(e) if e.error_len().is_none() => "UTF-8",
            Err(_) => "windows-1252",
        }
    };
    let text = decode(sample, encoding);
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).take(50).collect();
    let count = |line: &str, d: char| {
        let mut quoted = false;
        line.chars()
            .filter(|c| {
                if *c == '"' {
                    quoted = !quoted;
                }
                *c == d && !quoted
            })
            .count()
    };
    let mut best = (0.0, b',');
    for d in [';', '\t', '|', ','] {
        let counts: Vec<usize> = lines.iter().map(|l| count(l, d)).collect();
        let first = counts.first().copied().unwrap_or(0);
        if first == 0 {
            continue;
        }
        let consistent = counts.iter().filter(|c| **c == first).count() as f64 / counts.len() as f64;
        let score = consistent * (1.0 + (first as f64).ln_1p());
        if score > best.0 {
            best = (score, d as u8);
        }
    }
    let delimiter = best.1;
    let is_decimal = |f: &str, sep: char| {
        let f = f.trim().trim_matches('"').trim_start_matches(['-', '+']);
        f.split_once(sep).is_some_and(|(a, b)| {
            !a.is_empty() && !b.is_empty() && a.bytes().all(|c| c.is_ascii_digit()) && b.bytes().all(|c| c.is_ascii_digit())
        })
    };
    let fields = || lines.iter().skip(1).flat_map(|l| l.split(delimiter as char));
    let decimal_comma = delimiter != b','
        && fields().filter(|f| is_decimal(f, ',')).count() > fields().filter(|f| is_decimal(f, '.')).count();
    CsvFormat {
        delimiter,
        encoding,
        decimal_comma,
    }
}

fn decode(bytes: &[u8], label: &str) -> String {
    encoding_rs::Encoding::for_label(label.as_bytes())
        .unwrap_or(encoding_rs::UTF_8)
        .decode(bytes)
        .0
        .into_owned()
}

fn load_csv(path: &str, delimiter: Option<char>, has_header: bool) -> Result<DataFrame> {
    check_file(path)?;
    let mut sample = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(SNIFF_BYTES as u64).read_to_end(&mut sample))
        .map_err(|e| StatError::io(path, e))?;
    if sample.is_empty() {
        return Err(StatError::invalid(t!("El archivo está vacío.")));
    }
    let mut format = sniff_csv(&sample);
    if let Some(d) = delimiter {
        format.delimiter = u8::try_from(d).map_err(|_| StatError::invalid(t!("El delimitador debe ser un carácter ASCII.")))?;
    }
    let nulls = NullValues::AllColumns(["NA", "N/A", "NaN", "null", "NULL", "#N/A"].iter().map(|s| (*s).into()).collect());
    if format.encoding == "UTF-8" {
        let lf = LazyCsvReader::new(path.into())
            .with_separator(format.delimiter)
            .with_has_header(has_header)
            .with_infer_schema_length(Some(5_000))
            .with_try_parse_dates(true)
            .with_decimal_comma(format.decimal_comma)
            .with_null_values(Some(nulls.clone()))
            .with_truncate_ragged_lines(true)
            .with_glob(false)
            .finish()
            .map_err(polars_err)?;
        if let Ok(df) = collect_streaming(lf) {
            return Ok(df);
        }
        // A value beyond the sample contradicts the inferred type: read again
        // inferring from the whole file.
    }
    let bytes = std::fs::read(path).map_err(|e| StatError::io(path, e))?;
    let text = decode(&bytes, format.encoding);
    drop(bytes);
    CsvReadOptions::default()
        .with_has_header(has_header)
        .with_infer_schema_length(None)
        .map_parse_options(|o| {
            o.with_separator(format.delimiter)
                .with_try_parse_dates(true)
                .with_decimal_comma(format.decimal_comma)
                .with_null_values(Some(nulls.clone()))
                .with_truncate_ragged_lines(true)
        })
        .into_reader_with_file_handle(Cursor::new(text.into_bytes()))
        .finish()
        .map_err(polars_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::{kind_of, to_f64, to_strings, ColumnKind};

    fn csv(content: &[u8]) -> Result<DataFrame> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.csv");
        std::fs::write(&path, content).unwrap();
        load(
            &DataSource::Csv { path: path.display().to_string(), delimiter: None, has_header: true },
            &|_| Err(StatError::NotFound("x".into())),
        )
    }

    fn col(df: &DataFrame, n: &str) -> Vec<f64> {
        to_f64(crate::convert::get(df, n).unwrap()).unwrap()
    }

    #[test]
    fn detects_delimiter_and_types() {
        let df = csv(b"id,name,x,day\n1,\"a, b\",1.5,2024-01-01\n2,c,,2024-01-02\n").unwrap();
        assert_eq!(df.shape(), (2, 4));
        assert!(col(&df, "x")[1].is_nan());
        assert_eq!(kind_of(df.column("day").unwrap().dtype()), ColumnKind::Date);
        assert_eq!(kind_of(df.column("id").unwrap().dtype()), ColumnKind::Integer);
    }

    #[test]
    fn spanish_excel_export() {
        // Windows-1252, semicolons and decimal comma.
        let df = csv(b"regi\xf3n;importe\nM\xe1laga;1,5\nLe\xf3n;2,25\n").unwrap();
        assert_eq!(col(&df, "importe"), [1.5, 2.25]);
        let names = to_strings(df.column("región").unwrap().as_materialized_series()).unwrap();
        assert_eq!(names[0].as_deref(), Some("Málaga"));
    }

    #[test]
    fn late_type_change_is_recovered() {
        let mut s = String::from("v\n");
        for i in 0..6_000 {
            s.push_str(&format!("{i}\n"));
        }
        s.push_str("texto\n");
        let df = csv(s.as_bytes()).unwrap();
        assert_eq!(df.height(), 6_001);
        assert_eq!(kind_of(df.column("v").unwrap().dtype()), ColumnKind::Text);
    }

    #[test]
    fn parquet_and_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.parquet");
        let mut df = datasets::generate("ventas_retail", None).unwrap();
        ParquetWriter::new(std::fs::File::create(&path).unwrap()).finish(&mut df).unwrap();
        let none = |_: &str| Err(StatError::NotFound("x".into()));
        let back = load(&DataSource::Parquet { path: path.display().to_string() }, &none).unwrap();
        assert_eq!(back.shape(), df.shape());
        let missing = load(&DataSource::Parquet { path: "/nope.parquet".into() }, &none);
        assert!(matches!(missing, Err(StatError::Io { .. })));
        assert!(csv(b"").is_err());
        assert!(csv(b"a,b\n").is_err());
    }
}
