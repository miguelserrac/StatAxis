//! Changes typed by a person in a table of the project.

use crate::convert::{get, kind_of, to_epoch_ms, to_f64, to_strings, ColumnKind};
use crate::polars_err;
use crate::values::{is_missing, parse_boolean, parse_date, parse_numbers};
use polars::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use crate::reshape::{self, take, Search, SortKey};
use stataxis_core::i18n::Lang;
use stataxis_core::recipe::TargetType;
use stataxis_core::{t, tf, Result, StatError};

/// Largest table that can be written by hand.
const MAX_ROWS: usize = 2_000_000;
const MAX_COLUMNS: usize = 2_000;

/// Change of a table. Rows and columns are counted from zero.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TableEdit {
    /// Escribe un bloque de celdas; la tabla crece si no cabe.
    Write {
        row: usize,
        column: usize,
        /// Filas de textos o números; un valor vacío deja la celda sin dato.
        cells: Vec<Vec<serde_json::Value>>,
        /// La primera fila del bloque contiene los nombres de las columnas.
        #[serde(default)]
        header: bool,
    },
    /// Vacía un bloque de celdas.
    Clear { row: usize, column: usize, rows: usize, columns: usize },
    /// Continúa hacia abajo (o a la derecha) el patrón del principio de un bloque.
    Fill {
        row: usize,
        column: usize,
        rows: usize,
        columns: usize,
        /// Filas (o columnas) del bloque que sirven de patrón.
        pattern: usize,
        #[serde(default)]
        right: bool,
    },
    InsertRows { at: usize, count: usize },
    DeleteRows { rows: Vec<usize> },
    MoveRows { rows: Vec<usize>, to: usize },
    AddColumn {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        at: Option<usize>,
        /// Sin tipo, se decide con los primeros datos.
        #[serde(default)]
        kind: Option<TargetType>,
    },
    RenameColumn { from: String, to: String },
    DeleteColumns { columns: Vec<String> },
    MoveColumn { column: String, to: usize },
    SetKind { column: String, kind: TargetType },
    /// Ordena las filas por una o varias columnas.
    Sort { keys: Vec<SortKey> },
    /// Conserva solo las filas que cumplen una condición, como `x > 10 & grupo = "a"`.
    Keep { condition: String },
    /// Quita las filas repetidas; sin columnas se comparan todas.
    Dedupe {
        #[serde(default)]
        columns: Vec<String>,
    },
    /// Cambia un texto por otro.
    Replace {
        search: Search,
        with: String,
    },
}

/// Rows left by a change that only orders or removes them. `df` includes the
/// calculated columns, which can take part.
pub fn rows_after(df: &DataFrame, edit: &TableEdit) -> Result<Option<Vec<usize>>> {
    Ok(match edit {
        TableEdit::Sort { keys } => Some(reshape::order(df, keys)?),
        TableEdit::Dedupe { columns } => Some(reshape::distinct(df, columns)?),
        TableEdit::Keep { condition } => {
            let names: Vec<String> = df.get_column_names().iter().map(|n| n.to_string()).collect();
            let mask = crate::formula::Formula::parse(condition, &names)?.mask(df)?;
            let rows: Vec<usize> = mask.iter().enumerate().filter(|(_, m)| **m).map(|(i, _)| i).collect();
            if rows.is_empty() {
                return Err(StatError::invalid(t!("La selección de filas no deja ningún dato.")));
            }
            Some(rows)
        }
        _ => None,
    })
}

/// Empty table with columns that take their type from the first data.
pub fn blank(columns: usize, name: &str) -> Result<DataFrame> {
    let c = (1..=columns.max(1)).map(|i| Series::new_null(format!("{name}{i}").into(), 0).into_column()).collect();
    DataFrame::new(0, c).map_err(polars_err)
}

fn columns_of(df: &DataFrame) -> Vec<Series> {
    df.columns().iter().map(|c| c.as_materialized_series().clone()).collect()
}

fn build(rows: usize, columns: Vec<Series>) -> Result<DataFrame> {
    DataFrame::new(rows, columns.into_iter().map(|s| s.into_column()).collect()).map_err(polars_err)
}

/// Name that no other column has.
fn free(name: &str, taken: &[Series]) -> String {
    let used = |n: &str| taken.iter().any(|s| s.name().as_str() == n);
    if !used(name) {
        return name.into();
    }
    (2..).map(|i| format!("{name}_{i}")).find(|n| !used(n)).unwrap_or_else(|| name.into())
}

fn next_name(prefix: &str, taken: &[Series]) -> String {
    (taken.len() + 1..).map(|i| format!("{prefix}{i}")).find(|n| taken.iter().all(|s| s.name().as_str() != n)).unwrap_or_else(|| prefix.into())
}

fn lengthen(s: &Series, rows: usize) -> Result<Series> {
    if s.len() >= rows {
        return Ok(s.clone());
    }
    let mut out = s.clone();
    out.append(&Series::full_null(s.name().clone(), rows - s.len(), s.dtype())).map_err(polars_err)?;
    Ok(out.rechunk())
}

fn text(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) => (!s.trim().is_empty()).then(|| s.trim().to_string()),
        other => Some(other.to_string()),
    }
}

/// Values of a block column with the type of the column they go to.
enum Parsed {
    Null,
    Num(Vec<Option<f64>>),
    Text(Vec<Option<String>>),
    Bool(Vec<Option<bool>>),
    Date(Vec<Option<i64>>),
}

fn is_auto(s: &Series) -> bool {
    s.dtype() == &DataType::Null
}

/// Type that fits every value of a column that has none yet.
fn infer(cells: &[Option<&str>], lang: Lang) -> Parsed {
    let given: Vec<Option<&str>> = cells.iter().map(|c| c.filter(|s| !is_missing(s))).collect();
    if given.iter().all(Option::is_none) {
        // A lone dash or question mark is a missing value, not a text.
        return Parsed::Null;
    }
    let fits = |ok: usize| ok == given.iter().flatten().count();
    let n = parse_numbers(&given, lang);
    // `007` is a code: as a number it would lose its zeros.
    let code = given.iter().flatten().any(|s| s.len() > 1 && s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit()));
    if !code && fits(n.iter().flatten().count()) {
        return Parsed::Num(n);
    }
    let d: Vec<_> = given.iter().map(|c| c.and_then(parse_date)).collect();
    if fits(d.iter().flatten().count()) {
        return Parsed::Date(d);
    }
    Parsed::Text(cells.iter().map(|c| c.map(str::to_string)).collect())
}

fn parse_as(s: &Series, cells: &[Option<&str>], lang: Lang, first_row: usize) -> Result<Parsed> {
    let given: Vec<Option<&str>> = cells.iter().map(|c| c.filter(|s| !is_missing(s))).collect();
    let wrong = |i: usize, what: &str| {
        StatError::invalid(tf!("«{}» (fila {}) no se puede escribir en «{}», que es una columna de tipo {}. Cambia antes su tipo a texto si quieres guardarlo.", given[i].unwrap_or(""), first_row + i + 1, s.name(), what))
    };
    fn check<T>(v: Vec<Option<T>>, given: &[Option<&str>], fail: impl Fn(usize) -> StatError) -> Result<Vec<Option<T>>> {
        match (0..v.len()).find(|i| v[*i].is_none() && given[*i].is_some()) {
            Some(i) => Err(fail(i)),
            None => Ok(v),
        }
    }
    Ok(match kind_of(s.dtype()) {
        ColumnKind::Number | ColumnKind::Integer => Parsed::Num(check(parse_numbers(&given, lang), &given, |i| wrong(i, t!("número")))?),
        ColumnKind::Date => Parsed::Date(check(given.iter().map(|c| c.and_then(parse_date)).collect(), &given, |i| wrong(i, t!("fecha")))?),
        ColumnKind::Boolean => Parsed::Bool(check(given.iter().map(|c| c.and_then(parse_boolean)).collect(), &given, |i| wrong(i, t!("sí o no")))?),
        ColumnKind::Text => Parsed::Text(cells.iter().map(|c| c.map(str::to_string)).collect()),
    })
}

fn dates(name: &str, v: Vec<Option<i64>>) -> Result<Series> {
    let whole = v.iter().flatten().all(|ms| ms % 86_400_000 == 0);
    let s = Series::new(name.into(), v).cast(&DataType::Datetime(TimeUnit::Milliseconds, None)).map_err(polars_err)?;
    if whole { s.cast(&DataType::Date).map_err(polars_err) } else { Ok(s) }
}

/// Replaces the cells from `row` on. The column has already the final length.
fn put(s: &Series, row: usize, cells: &[Option<&str>], lang: Lang) -> Result<Series> {
    let parsed = if is_auto(s) { infer(cells, lang) } else { parse_as(s, cells, lang, row)? };
    let name = s.name().as_str();
    fn over<T: Clone>(mut all: Vec<Option<T>>, row: usize, new: Vec<Option<T>>) -> Vec<Option<T>> {
        all[row..row + new.len()].clone_from_slice(&new);
        all
    }
    let n = s.len();
    Ok(match parsed {
        Parsed::Null => s.clone(),
        Parsed::Num(v) => {
            let old = if is_auto(s) { vec![None; n] } else { to_f64(s)?.into_iter().map(|x| x.is_finite().then_some(x)).collect() };
            let whole = is_auto(s) || kind_of(s.dtype()) == ColumnKind::Integer;
            let integral = |x: &f64| x.fract() == 0.0 && x.abs() < 9e15;
            let v = over(old, row, v);
            if whole && v.iter().flatten().all(integral) {
                Series::new(name.into(), v.iter().map(|x| x.map(|x| x as i64)).collect::<Vec<_>>())
            } else {
                Series::new(name.into(), v)
            }
        }
        Parsed::Text(v) => Series::new(name.into(), over(if is_auto(s) { vec![None; n] } else { to_strings(s)? }, row, v)),
        Parsed::Bool(v) => Series::new(name.into(), over(s.bool().map_err(polars_err)?.iter().collect(), row, v)),
        Parsed::Date(v) => dates(name, over(if is_auto(s) { vec![None; n] } else { to_epoch_ms(s)? }, row, v))?,
    })
}

fn limits(rows: usize, columns: usize) -> Result<()> {
    if rows > MAX_ROWS || columns > MAX_COLUMNS {
        return Err(StatError::invalid(tf!("Una tabla puede tener hasta {} filas y {} columnas.", MAX_ROWS, MAX_COLUMNS)));
    }
    Ok(())
}

/// Whether the first row of a pasted block looks like the names of the columns.
fn looks_like_header(cells: &[Vec<Option<String>>], lang: Lang) -> bool {
    let [head, body @ ..] = cells else { return false };
    let value = |s: &str| crate::values::parse_number(s, lang).is_some() || parse_date(s).is_some();
    if body.is_empty() || head.iter().any(|h| h.as_ref().is_none_or(|h| value(h))) {
        return false;
    }
    let mut names: Vec<&String> = head.iter().flatten().collect();
    names.sort();
    names.windows(2).all(|w| w[0] != w[1]) && body.iter().any(|r| r.iter().flatten().any(|c| value(c)))
}

fn write(df: &DataFrame, row: usize, column: usize, cells: &[Vec<serde_json::Value>], header: bool, prefix: &str, lang: Lang) -> Result<DataFrame> {
    let mut block: Vec<Vec<Option<String>>> = cells.iter().map(|r| r.iter().map(text).collect()).collect();
    let width = block.iter().map(Vec::len).max().unwrap_or(0);
    block.iter_mut().for_each(|r| r.resize(width, None));
    if width == 0 {
        return Ok(df.clone());
    }
    let mut columns = columns_of(df);
    let untouched = df.height() == 0 && row == 0;
    let names = if header || (untouched && looks_like_header(&block, lang)) { Some(block.remove(0)) } else { None };
    limits(row + block.len(), column + width)?;
    while columns.len() < column + width {
        let name = next_name(prefix, &columns);
        columns.push(Series::new_null(name.as_str().into(), df.height()));
    }
    let height = df.height().max(row + block.len());
    for s in &mut columns {
        *s = lengthen(s, height)?;
    }
    if let Some(names) = names {
        for (i, n) in names.iter().enumerate() {
            let Some(n) = n else { continue };
            let others: Vec<Series> = columns.iter().enumerate().filter(|(k, _)| *k != column + i).map(|x| x.1.clone()).collect();
            let name = free(n, &others);
            columns[column + i].rename(name.as_str().into());
        }
    }
    for i in 0..width {
        let v: Vec<Option<&str>> = block.iter().map(|r| r[i].as_deref()).collect();
        columns[column + i] = put(&columns[column + i], row, &v, lang)?;
    }
    build(height, columns)
}

/// Removes the empty rows at the end, down to `floor`.
fn trimmed(df: DataFrame, floor: usize) -> DataFrame {
    let mut n = df.height();
    while n > floor && df.columns().iter().all(|c| c.as_materialized_series().get(n - 1).is_ok_and(|v| v.is_null())) {
        n -= 1;
    }
    if n == df.height() { df } else { df.head(Some(n)) }
}

fn clear(s: &Series, row: usize, rows: usize) -> Result<Series> {
    let end = (row + rows).min(s.len());
    if row >= end || is_auto(s) {
        return Ok(s.clone());
    }
    let mut out = s.slice(0, row);
    out.append(&Series::full_null(s.name().clone(), end - row, s.dtype())).map_err(polars_err)?;
    out.append(&s.slice(end as i64, s.len() - end)).map_err(polars_err)?;
    Ok(out.rechunk())
}

/// Continues a pattern: an arithmetic progression when there are at least two
/// numbers with a constant step, a repetition otherwise.
fn continued(pattern: &[Option<String>], n: usize) -> Vec<Option<String>> {
    let v: Vec<f64> = pattern.iter().map_while(|p| p.as_ref().and_then(|p| p.parse().ok())).collect();
    if v.len() == pattern.len() && v.len() > 1 {
        let step = (v[v.len() - 1] - v[0]) / (v.len() - 1) as f64;
        if v.windows(2).all(|w| (w[1] - w[0] - step).abs() <= 1e-9 * step.abs().max(1e-300)) {
            // Rounding hides the noise of 0.1 + 0.2.
            return (0..n).map(|i| Some(format!("{:.12}", v[0] + step * i as f64)).map(|s| s.trim_end_matches('0').trim_end_matches('.').to_string())).collect();
        }
    }
    (0..n).map(|i| pattern[i % pattern.len()].clone()).collect()
}

/// Exact text of the cells, which can be written back without loss.
pub(crate) fn exact(s: &Series, row: usize, rows: usize) -> Result<Vec<Option<String>>> {
    let s = s.slice(row as i64, rows);
    let mut v = if kind_of(s.dtype()) == ColumnKind::Number { to_f64(&s)?.into_iter().map(|x| x.is_finite().then(|| x.to_string())).collect() } else { to_strings(&s)? };
    v.resize(rows, None);
    Ok(v.into_iter().map(|x: Option<String>| x.map(|x| stataxis_core::i18n::local(&x).to_string())).collect())
}

fn fill(df: &DataFrame, e: &Block, pattern: usize, right: bool, prefix: &str) -> Result<DataFrame> {
    let columns = columns_of(df);
    let known = columns.len().saturating_sub(e.column).min(e.columns);
    let mut block: Vec<Vec<Option<String>>> = columns.iter().skip(e.column).take(known).map(|s| exact(s, e.row, e.rows)).collect::<Result<_>>()?;
    block.resize(e.columns, vec![None; e.rows]);
    let pattern = pattern.clamp(1, if right { e.columns } else { e.rows });
    if right {
        for r in 0..e.rows {
            let start: Vec<_> = block[..pattern].iter().map(|c| c[r].clone()).collect();
            for (c, v) in continued(&start, e.columns).into_iter().enumerate() {
                block[c][r] = v;
            }
        }
    } else {
        for c in &mut block {
            *c = continued(&c[..pattern], e.rows);
        }
    }
    let cells: Vec<Vec<serde_json::Value>> = (0..e.rows).map(|r| block.iter().map(|c| c[r].clone().into()).collect()).collect();
    // The texts above always use the decimal point.
    write(df, e.row, e.column, &cells, false, prefix, Lang::En)
}

struct Block {
    row: usize,
    column: usize,
    rows: usize,
    columns: usize,
}

fn index(columns: &[Series], name: &str) -> Result<usize> {
    columns.iter().position(|s| s.name().as_str() == name).ok_or_else(|| StatError::ColumnNotFound(name.into()))
}

fn checked_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() { Err(StatError::invalid(t!("El nombre no puede estar vacío."))) } else { Ok(name) }
}

/// Applies a change. `prefix` names the columns created without a name.
pub fn apply(df: &DataFrame, edit: &TableEdit, prefix: &str, lang: Lang) -> Result<DataFrame> {
    match edit {
        TableEdit::Write { row, column, cells, header } => write(df, *row, *column, cells, *header, prefix, lang),
        TableEdit::Clear { row, column, rows, columns } => {
            let mut c = columns_of(df);
            for s in c.iter_mut().skip(*column).take(*columns) {
                *s = clear(s, *row, *rows)?;
            }
            let out = build(df.height(), c)?;
            Ok(if row + rows >= df.height() { trimmed(out, *row) } else { out })
        }
        TableEdit::Fill { row, column, rows, columns, pattern, right } => {
            limits(row + rows, column + columns)?;
            fill(df, &Block { row: *row, column: *column, rows: *rows, columns: *columns }, *pattern, *right, prefix)
        }
        TableEdit::InsertRows { at, count } => {
            limits(df.height() + count, 0)?;
            let at = (*at).min(df.height());
            let c = columns_of(df)
                .iter()
                .map(|s| {
                    let mut out = s.slice(0, at);
                    out.append(&Series::full_null(s.name().clone(), *count, s.dtype())).map_err(polars_err)?;
                    out.append(&s.slice(at as i64, s.len() - at)).map_err(polars_err)?;
                    Ok(out.rechunk())
                })
                .collect::<Result<_>>()?;
            build(df.height() + count, c)
        }
        TableEdit::DeleteRows { rows } => {
            let gone: std::collections::HashSet<usize> = rows.iter().copied().collect();
            take(df, &(0..df.height()).filter(|r| !gone.contains(r)).collect::<Vec<_>>())
        }
        TableEdit::MoveRows { rows, to } => {
            let moved: std::collections::BTreeSet<usize> = rows.iter().copied().filter(|r| *r < df.height()).collect();
            let rest = |range: std::ops::Range<usize>| range.filter(|r| !moved.contains(r)).collect::<Vec<_>>();
            let to = (*to).min(df.height());
            take(df, &[rest(0..to), moved.iter().copied().collect(), rest(to..df.height())].concat())
        }
        TableEdit::AddColumn { name, at, kind } => {
            let mut c = columns_of(df);
            limits(df.height(), c.len() + 1)?;
            let name = match name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
                Some(n) if c.iter().any(|s| s.name().as_str() == n) => return Err(StatError::invalid(tf!("Ya existe una columna llamada «{}».", n))),
                Some(n) => n.to_string(),
                None => next_name(prefix, &c),
            };
            let s = Series::full_null(name.as_str().into(), df.height(), &kind.map_or(DataType::Null, dtype));
            c.insert(at.unwrap_or(c.len()).min(c.len()), s);
            build(df.height(), c)
        }
        TableEdit::RenameColumn { from, to } => {
            let mut c = columns_of(df);
            let (i, to) = (index(&c, from)?, checked_name(to)?);
            if from != to && index(&c, to).is_ok() {
                return Err(StatError::invalid(tf!("Ya existe una columna llamada «{}».", to)));
            }
            c[i].rename(to.into());
            build(df.height(), c)
        }
        TableEdit::DeleteColumns { columns } => {
            let mut c = columns_of(df);
            for n in columns {
                index(&c, n)?;
            }
            c.retain(|s| !columns.iter().any(|n| n == s.name().as_str()));
            if c.is_empty() {
                return Err(StatError::invalid(t!("La tabla debe conservar al menos una columna.")));
            }
            build(df.height(), c)
        }
        TableEdit::MoveColumn { column, to } => {
            let mut c = columns_of(df);
            let s = c.remove(index(&c, column)?);
            c.insert((*to).min(c.len()), s);
            build(df.height(), c)
        }
        TableEdit::SetKind { column, kind } => {
            let s = get(df, column)?;
            if is_auto(s) || s.null_count() == s.len() {
                let mut out = df.clone();
                out.with_column(Series::full_null(column.as_str().into(), df.height(), &dtype(*kind)).into_column()).map_err(polars_err)?;
                return Ok(out);
            }
            crate::recipe::cast(df, column, *kind)
        }
        TableEdit::Sort { .. } | TableEdit::Keep { .. } | TableEdit::Dedupe { .. } => take(df, &rows_after(df, edit)?.unwrap_or_default()),
        TableEdit::Replace { search, with } => {
            let mut c = columns_of(df);
            for s in c.iter_mut().filter(|s| search.covers(s.name()) && !is_auto(s)) {
                let old = exact(s, 0, s.len())?;
                let new: Vec<Option<String>> = old.iter().map(|v| v.as_ref().and_then(|v| search.replaced(v, with))).collect();
                if new.iter().all(Option::is_none) {
                    continue;
                }
                let merged: Vec<Option<&str>> = new.iter().zip(&old).map(|(n, o)| n.as_deref().or(o.as_deref()).filter(|v| !v.is_empty())).collect();
                // The rest of the numbers are written with a decimal point.
                let lang = if with.contains(',') && !with.contains('.') { Lang::Es } else { Lang::En };
                *s = put(s, 0, &merged, lang)?;
            }
            build(df.height(), c)
        }
    }
}

fn dtype(kind: TargetType) -> DataType {
    match kind {
        TargetType::Number => DataType::Float64,
        TargetType::Integer => DataType::Int64,
        TargetType::Text => DataType::String,
        TargetType::Date => DataType::Date,
    }
}

/// Block of cells as text separated by tabs, for the clipboard.
pub fn copy(df: &DataFrame, row: usize, column: usize, rows: usize, columns: usize, header: bool, lang: Lang) -> Result<String> {
    let rows = rows.min(df.height().saturating_sub(row));
    let c: Vec<Series> = columns_of(df).into_iter().skip(column).take(columns).collect();
    if rows.saturating_mul(c.len()) > 5_000_000 {
        return Err(StatError::invalid(t!("La selección es demasiado grande para copiarla. Exporta la tabla.")));
    }
    let clean = |s: String| if s.contains(['\t', '\n', '"']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s };
    let cells: Vec<Vec<Option<String>>> = c
        .iter()
        .map(|s| {
            let v = exact(s, row, rows)?;
            Ok(if kind_of(s.dtype()) == ColumnKind::Number && lang == Lang::Es { v.into_iter().map(|x| x.map(|x| x.replace('.', ","))).collect() } else { v })
        })
        .collect::<Result<_>>()?;
    let mut out = String::new();
    if header {
        out.push_str(&c.iter().map(|s| clean(s.name().to_string())).collect::<Vec<_>>().join("\t"));
        out.push('\n');
    }
    for r in 0..rows {
        let line: Vec<String> = cells.iter().map(|c| c[r].clone().map_or_else(String::new, clean)).collect();
        out.push_str(&line.join("\t"));
        out.push('\n');
    }
    Ok(out)
}

/// Splits a text copied from a spreadsheet; quoted cells may hold tabs and line breaks.
pub fn parse_clipboard(text: &str) -> Vec<Vec<serde_json::Value>> {
    let mut rows = vec![vec![String::new()]];
    let mut quoted = false;
    let mut chars = text.chars().filter(|c| *c != '\r').peekable();
    while let Some(c) = chars.next() {
        let last = rows.last_mut().and_then(|r| r.last_mut());
        let Some(cell) = last else { break };
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if cell.is_empty() => quoted = true,
            '\t' if !quoted => {
                if let Some(r) = rows.last_mut() {
                    r.push(String::new());
                }
            }
            '\n' if !quoted => rows.push(vec![String::new()]),
            c => cell.push(c),
        }
    }
    if rows.last().is_some_and(|r| r.len() == 1 && r[0].is_empty()) {
        rows.pop();
    }
    rows.into_iter().map(|r| r.into_iter().map(serde_json::Value::from).collect()).collect()
}

/// Compressed copy of a table, to keep it inside the project file.
pub fn pack(df: &DataFrame) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    ParquetWriter::new(&mut out).with_compression(ParquetCompression::Zstd(None)).finish(&mut df.clone()).map_err(polars_err)?;
    Ok(out)
}

pub fn unpack(bytes: Vec<u8>) -> Result<DataFrame> {
    ParquetReader::new(std::io::Cursor::new(bytes)).finish().map_err(polars_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::page;
    use serde_json::json;

    fn edit(df: &DataFrame, v: serde_json::Value) -> Result<DataFrame> {
        apply(df, &serde_json::from_value(v).unwrap(), "C", Lang::Es)
    }
    fn cells(df: &DataFrame) -> serde_json::Value {
        json!(page(df, 0, 100).unwrap())
    }
    fn kinds(df: &DataFrame) -> Vec<ColumnKind> {
        df.columns().iter().map(|c| kind_of(c.dtype())).collect()
    }
    fn paste(df: &DataFrame, row: usize, column: usize, text: &str) -> DataFrame {
        edit(df, json!({ "op": "write", "row": row, "column": column, "cells": parse_clipboard(text) })).unwrap()
    }

    #[test]
    fn a_block_from_a_spreadsheet_creates_rows_columns_and_types() {
        let t = paste(&blank(2, "C").unwrap(), 0, 0, "peso\tgrupo\tfecha\tcodigo\r\n1.234,5\ta\t31/12/2024\t007\r\n2\t\"b\tc\"\t01/01/2025\t010\r\n\ta\t\t\r\n");
        assert_eq!((t.height(), t.width()), (3, 4));
        assert_eq!(t.get_column_names(), ["peso", "grupo", "fecha", "codigo"]);
        assert_eq!(kinds(&t), [ColumnKind::Number, ColumnKind::Text, ColumnKind::Date, ColumnKind::Text]);
        assert_eq!(cells(&t), json!([[1234.5, "a", "2024-12-31", "007"], [2.0, "b\tc", "2025-01-01", "010"], [null, "a", null, null]]));
        // Pasting over a table with data never takes the first row as names.
        let u = paste(&t, 3, 1, "x\n1");
        assert_eq!((u.height(), u.get_column_names()[1].as_str()), (5, "grupo"));
    }

    #[test]
    fn typing_keeps_the_type_of_the_column() {
        let t = paste(&blank(1, "C").unwrap(), 0, 0, "1\n2");
        assert_eq!(kinds(&t), [ColumnKind::Integer]);
        let e = edit(&t, json!({"op":"write","row":0,"column":0,"cells":[["hola"]]})).unwrap_err();
        assert!(stataxis_core::i18n::local(&e.to_string()).contains("hola"));
        let t = edit(&t, json!({"op":"write","row":3,"column":0,"cells":[["2,5"]]})).unwrap();
        assert_eq!(cells(&t), json!([[1.0], [2.0], [null], [2.5]]));
        let t = edit(&t, json!({"op":"set_kind","column":"C1","kind":"text"})).unwrap();
        let t = edit(&t, json!({"op":"write","row":0,"column":0,"cells":[["hola"]]})).unwrap();
        assert_eq!(cells(&t)[0], json!(["hola"]));
    }

    #[test]
    fn rows_and_columns_are_added_moved_and_removed() {
        let t = paste(&blank(2, "C").unwrap(), 0, 0, "1\ta\n2\tb\n3\tc");
        let u = edit(&t, json!({"op":"insert_rows","at":1,"count":2})).unwrap();
        assert_eq!(cells(&u), json!([[1.0, "a"], [null, null], [null, null], [2.0, "b"], [3.0, "c"]]));
        assert_eq!(cells(&edit(&u, json!({"op":"delete_rows","rows":[1, 2, 0]})).unwrap()), json!([[2.0, "b"], [3.0, "c"]]));
        assert_eq!(cells(&edit(&t, json!({"op":"move_rows","rows":[2],"to":0})).unwrap()), json!([[3.0, "c"], [1.0, "a"], [2.0, "b"]]));
        let u = edit(&t, json!({"op":"add_column","at":0})).unwrap();
        assert_eq!(u.get_column_names(), ["C3", "C1", "C2"]);
        let u = edit(&u, json!({"op":"move_column","column":"C3","to":2})).unwrap();
        let u = edit(&u, json!({"op":"rename_column","from":"C3","to":" nota "})).unwrap();
        assert_eq!(u.get_column_names(), ["C1", "C2", "nota"]);
        assert!(edit(&u, json!({"op":"rename_column","from":"C1","to":"C2"})).is_err());
        assert!(edit(&u, json!({"op":"add_column","name":"C1"})).is_err());
        assert!(edit(&t, json!({"op":"delete_columns","columns":["C1","C2"]})).is_err());
        assert_eq!(edit(&u, json!({"op":"delete_columns","columns":["C1"]})).unwrap().width(), 2);
    }

    #[test]
    fn clearing_and_filling() {
        let t = paste(&blank(2, "C").unwrap(), 0, 0, "1\ta\n3\tb\n9\tc");
        let u = edit(&t, json!({"op":"fill","row":0,"column":0,"rows":5,"columns":2,"pattern":2})).unwrap();
        assert_eq!(cells(&u), json!([[1.0, "a"], [3.0, "b"], [5.0, "a"], [7.0, "b"], [9.0, "a"]]));
        let u = edit(&t, json!({"op":"fill","row":0,"column":0,"rows":3,"columns":1,"pattern":1})).unwrap();
        assert_eq!(cells(&u), json!([[1.0, "a"], [1.0, "b"], [1.0, "c"]]));
        let u = edit(&t, json!({"op":"fill","row":0,"column":0,"rows":1,"columns":4,"pattern":1,"right":true})).unwrap();
        assert_eq!(cells(&u)[0], json!([1.0, "1", 1.0, 1.0]));
        let u = edit(&t, json!({"op":"clear","row":1,"column":0,"rows":2,"columns":2})).unwrap();
        assert_eq!(u.height(), 1);
        let u = edit(&t, json!({"op":"clear","row":0,"column":0,"rows":1,"columns":1})).unwrap();
        assert_eq!(cells(&u)[0], json!([null, "a"]));
    }

    #[test]
    fn copies_can_be_pasted_back() {
        let t = paste(&blank(3, "C").unwrap(), 0, 0, "1,5\t\"a\tb\"\t2024-01-02\n0,1\t\t\n");
        let s = copy(&t, 0, 0, 10, 10, true, Lang::Es).unwrap();
        assert_eq!(s, "C1\tC2\tC3\n1,5\t\"a\tb\"\t2024-01-02\n0,1\t\t\n");
        assert_eq!(cells(&paste(&blank(1, "C").unwrap(), 0, 0, &s)), cells(&t));
        assert_eq!(cells(&unpack(pack(&t).unwrap()).unwrap()), cells(&t));
        let empty = blank(2, "C").unwrap();
        assert_eq!(unpack(pack(&empty).unwrap()).unwrap().shape(), (0, 2));
    }
}
