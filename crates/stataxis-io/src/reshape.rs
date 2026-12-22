//! Operations over whole tables: order, repeated rows, search, and changes of shape.

use crate::convert::{get, kind_of, to_f64, ColumnKind};
use crate::polars_err;
use polars::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::{t, tf, Result, StatError};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SortKey {
    pub column: String,
    #[serde(default)]
    pub descending: bool,
}

/// Rows of the table ordered by several columns; missing values go last.
pub fn order(df: &DataFrame, keys: &[SortKey]) -> Result<Vec<usize>> {
    enum Key {
        Num(Vec<f64>),
        Text(Vec<Option<String>>),
    }
    let data: Vec<(Key, bool)> = keys
        .iter()
        .map(|k| {
            let s = get(df, &k.column)?;
            let key = match kind_of(s.dtype()) {
                ColumnKind::Number | ColumnKind::Integer => Key::Num(to_f64(s)?),
                // Dates are written in an order that sorts as text.
                _ => Key::Text(shown(s)?),
            };
            Ok((key, k.descending))
        })
        .collect::<Result<_>>()?;
    let mut rows: Vec<usize> = (0..df.height()).collect();
    let turn = |o: Ordering, down: bool| if down { o.reverse() } else { o };
    rows.sort_by(|a, b| {
        for (key, down) in &data {
            let o = match key {
                Key::Num(v) => match (v[*a].is_finite(), v[*b].is_finite()) {
                    (true, true) => turn(v[*a].total_cmp(&v[*b]), *down),
                    (x, y) => y.cmp(&x),
                },
                Key::Text(v) => match (&v[*a], &v[*b]) {
                    (Some(x), Some(y)) => turn(x.cmp(y), *down),
                    (x, y) => y.is_some().cmp(&x.is_some()),
                },
            };
            if o.is_ne() {
                return o;
            }
        }
        Ordering::Equal
    });
    Ok(rows)
}

/// First appearance of each combination of values; no columns means all of them.
pub fn distinct(df: &DataFrame, columns: &[String]) -> Result<Vec<usize>> {
    let names: Vec<String> = if columns.is_empty() { df.get_column_names().iter().map(|n| n.to_string()).collect() } else { columns.to_vec() };
    let keys = texts(df, &names)?;
    let mut seen = HashSet::new();
    Ok((0..df.height()).filter(|r| seen.insert(keys.iter().map(|k| k[*r].as_deref()).collect::<Vec<_>>())).collect())
}

fn shown(s: &Series) -> Result<Vec<Option<String>>> {
    crate::edit::exact(s, 0, s.len())
}

fn texts(df: &DataFrame, names: &[String]) -> Result<Vec<Vec<Option<String>>>> {
    names.iter().map(|n| shown(get(df, n)?)).collect()
}

pub fn take(df: &DataFrame, rows: &[usize]) -> Result<DataFrame> {
    let idx = IdxCa::from_vec("i".into(), rows.iter().map(|r| *r as IdxSize).collect());
    df.take(&idx).map_err(polars_err)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Search {
    pub text: String,
    /// Columnas en las que se busca; ninguna significa todas.
    #[serde(default)]
    pub columns: Vec<String>,
    /// La celda completa debe coincidir.
    #[serde(default)]
    pub whole: bool,
    #[serde(default)]
    pub match_case: bool,
}

impl Search {
    pub fn covers(&self, column: &str) -> bool {
        self.columns.is_empty() || self.columns.iter().any(|c| c == column)
    }

    fn found(&self, cell: &str) -> bool {
        match (self.whole, self.match_case) {
            (true, true) => cell == self.text,
            (true, false) => cell.to_lowercase() == self.text.to_lowercase(),
            (false, true) => cell.contains(&self.text),
            (false, false) => cell.to_lowercase().contains(&self.text.to_lowercase()),
        }
    }

    /// The cell with the text changed, or nothing when it does not appear.
    pub fn replaced(&self, cell: &str, with: &str) -> Option<String> {
        if !self.found(cell) {
            return None;
        }
        if self.whole {
            return Some(with.into());
        }
        if self.match_case {
            return Some(cell.replace(&self.text, with));
        }
        // Compared letter by letter, because lower case may change the length.
        let needle: Vec<String> = self.text.chars().map(|c| c.to_lowercase().collect()).collect();
        let chars: Vec<char> = cell.chars().collect();
        let mut out = String::new();
        let mut i = 0;
        while i < chars.len() {
            let hit = i + needle.len() <= chars.len() && needle.iter().zip(&chars[i..]).all(|(n, c)| *n == c.to_lowercase().collect::<String>());
            if hit {
                out.push_str(with);
                i += needle.len();
            } else {
                out.push(chars[i]);
                i += 1;
            }
        }
        Some(out)
    }
}

/// Cells (row and column) where a text appears, up to `limit`, and how many there are.
pub fn find(df: &DataFrame, s: &Search, limit: usize) -> Result<(Vec<(usize, usize)>, usize)> {
    if s.text.is_empty() {
        return Ok((vec![], 0));
    }
    let mut hits = Vec::new();
    for (c, column) in df.columns().iter().enumerate().filter(|(_, c)| s.covers(c.name())) {
        let cells = shown(column.as_materialized_series())?;
        hits.extend(cells.iter().enumerate().filter(|(_, v)| v.as_ref().is_some_and(|v| s.found(v))).map(|(r, _)| (r, c)));
    }
    hits.sort_unstable();
    let n = hits.len();
    hits.truncate(limit);
    Ok((hits, n))
}

/// Combinations of values of some columns with the number of rows of each, in
/// the order of the values. Rows where any is missing are left out.
pub fn combinations(df: &DataFrame, columns: &[String], limit: usize) -> Result<Vec<(Vec<String>, usize)>> {
    let keys: Vec<SortKey> = columns.iter().map(|c| SortKey { column: c.clone(), descending: false }).collect();
    let cells = texts(df, columns)?;
    let mut out: Vec<(Vec<String>, usize)> = Vec::new();
    let mut at: HashMap<Vec<&str>, usize> = HashMap::new();
    for r in order(df, &keys)? {
        let Some(key) = cells.iter().map(|c| c[r].as_deref()).collect::<Option<Vec<_>>>() else { continue };
        let i = *at.entry(key.clone()).or_insert(out.len());
        if i == out.len() {
            if i == limit {
                return Err(StatError::invalid(tf!("Hay más de {} valores distintos.", limit)));
            }
            out.push((key.into_iter().map(str::to_string).collect(), 0));
        }
        out[i].1 += 1;
    }
    Ok(out)
}

fn free(name: &str, taken: &HashSet<String>) -> String {
    if !taken.contains(name) {
        return name.into();
    }
    (2..).map(|i| format!("{name}_{i}")).find(|n| !taken.contains(n)).unwrap_or_else(|| name.into())
}

/// Puts several columns one under another, with a column that tells them apart.
pub fn stack(df: &DataFrame, columns: &[String], keep: &[String], value: &str, label: &str) -> Result<DataFrame> {
    if columns.len() < 2 {
        return Err(StatError::invalid(t!("Elige al menos dos columnas para apilar.")));
    }
    let (n, k) = (df.height(), columns.len());
    let parts: Vec<&Series> = columns.iter().map(|c| get(df, c)).collect::<Result<_>>()?;
    let numeric = parts.iter().all(|s| matches!(kind_of(s.dtype()), ColumnKind::Number | ColumnKind::Integer));
    let same = parts.iter().all(|s| s.dtype() == parts[0].dtype());
    let mut values = if same { parts[0].clone() } else if numeric { parts[0].cast(&DataType::Float64).map_err(polars_err)? } else { Series::new("v".into(), shown(parts[0])?) };
    for s in &parts[1..] {
        let s = if same { (*s).clone() } else if numeric { s.cast(&DataType::Float64).map_err(polars_err)? } else { Series::new("v".into(), shown(s)?) };
        values.append(&s).map_err(polars_err)?;
    }
    let rows: Vec<usize> = (0..k).flat_map(|_| 0..n).collect();
    let mut out: Vec<Column> = Vec::new();
    let mut taken = HashSet::new();
    if !keep.is_empty() {
        let kept = take(&df.select(keep).map_err(polars_err)?, &rows)?;
        taken.extend(keep.iter().cloned());
        out.extend(kept.columns().iter().cloned());
    }
    let label = free(label, &taken);
    taken.insert(label.clone());
    out.push(Series::new(label.as_str().into(), columns.iter().flat_map(|c| std::iter::repeat_n(c.as_str(), n)).collect::<Vec<_>>()).into_column());
    let mut values = values.rechunk();
    values.rename(free(value, &taken).as_str().into());
    out.push(values.into_column());
    DataFrame::new(n * k, out).map_err(polars_err)
}

/// The opposite of [`stack`]: one column for each value of `label`. Without
/// `keep`, the values of each group are simply written one under another.
pub fn unstack(df: &DataFrame, label: &str, value: &str, keep: &[String]) -> Result<DataFrame> {
    let labels = shown(get(df, label)?)?;
    let values = get(df, value)?;
    let mut groups: Vec<&str> = Vec::new();
    let mut position: HashMap<&str, usize> = HashMap::new();
    for l in labels.iter().flatten() {
        position.entry(l).or_insert_with(|| {
            groups.push(l);
            groups.len() - 1
        });
    }
    if groups.is_empty() || groups.len() > 500 {
        return Err(StatError::invalid(tf!("«{}» debe tener entre 1 y 500 valores distintos; tiene {}.", label, groups.len())));
    }
    let keys = texts(df, keep)?;
    let mut first: Vec<usize> = Vec::new();
    let mut rows: HashMap<Vec<Option<&str>>, usize> = HashMap::new();
    let mut cells: Vec<Vec<Option<IdxSize>>> = vec![Vec::new(); groups.len()];
    for (r, l) in labels.iter().enumerate() {
        let Some(l) = l else { continue };
        let g = position[l.as_str()];
        if keep.is_empty() {
            cells[g].push(Some(r as IdxSize));
            continue;
        }
        let at = *rows.entry(keys.iter().map(|k| k[r].as_deref()).collect()).or_insert_with(|| {
            first.push(r);
            first.len() - 1
        });
        if cells[g].len() <= at {
            cells[g].resize(at + 1, None);
        }
        if cells[g][at].is_some() {
            return Err(StatError::invalid(tf!("Hay varias filas con «{}» y las mismas columnas de identificación. Añade otra columna que las distinga.", l)));
        }
        cells[g][at] = Some(r as IdxSize);
    }
    let height = if keep.is_empty() { cells.iter().map(Vec::len).max().unwrap_or(0) } else { first.len() };
    let mut out: Vec<Column> = Vec::new();
    let mut taken: HashSet<String> = keep.iter().cloned().collect();
    if !keep.is_empty() {
        out.extend(take(&df.select(keep).map_err(polars_err)?, &first)?.columns().iter().cloned());
    }
    for (g, mut c) in groups.iter().zip(cells) {
        c.resize(height, None);
        let idx: IdxCa = c.into_iter().collect();
        let mut s = values.take(&idx).map_err(polars_err)?;
        let name = free(g, &taken);
        s.rename(name.as_str().into());
        taken.insert(name);
        out.push(s.into_column());
    }
    DataFrame::new(height, out).map_err(polars_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::page;
    use serde_json::json;

    fn frame() -> DataFrame {
        df!["id" => ["a", "b", "c", "a"], "x" => [Some(2.0), None, Some(1.0), Some(2.0)], "y" => [1i64, 2, 3, 1]].unwrap()
    }
    fn cells(d: &DataFrame) -> serde_json::Value {
        json!(page(d, 0, 99).unwrap())
    }
    fn key(c: &str, d: bool) -> SortKey {
        SortKey { column: c.into(), descending: d }
    }

    #[test]
    fn rows_are_ordered_and_told_apart() {
        assert_eq!(order(&frame(), &[key("x", false)]).unwrap(), [2, 0, 3, 1]);
        assert_eq!(order(&frame(), &[key("x", true), key("y", true)]).unwrap(), [0, 3, 2, 1], "missing values stay last");
        assert_eq!(order(&frame(), &[key("id", false), key("y", false)]).unwrap(), [0, 3, 1, 2]);
        assert_eq!(distinct(&frame(), &[]).unwrap(), [0, 1, 2]);
        assert_eq!(distinct(&frame(), &["y".into()]).unwrap(), [0, 1, 2]);
        assert!(order(&frame(), &[key("z", false)]).is_err());
        assert_eq!(combinations(&frame(), &["x".into(), "id".into()], 5).unwrap(), [(vec!["1".into(), "c".into()], 1), (vec!["2".into(), "a".into()], 2)]);
        assert!(combinations(&frame(), &["id".into()], 2).is_err());
    }

    #[test]
    fn texts_are_found_and_replaced() {
        let s = |text: &str, whole, match_case| Search { text: text.into(), columns: vec![], whole, match_case };
        assert_eq!(find(&frame(), &s("2", false, false), 10).unwrap(), (vec![(0, 1), (1, 2), (3, 1)], 3));
        assert_eq!(find(&frame(), &s("A", true, true), 10).unwrap().1, 0);
        assert_eq!(s("ES", false, false).replaced("mesestes", "X").unwrap(), "mXXtX");
        assert_eq!(s("no", false, false).replaced("si", "X"), None);
    }

    #[test]
    fn stacking_and_back() {
        let s = stack(&frame(), &["x".into(), "y".into()], &["id".into()], "valor", "columna").unwrap();
        assert_eq!((s.height(), s.get_column_names()[2].as_str()), (8, "valor"));
        assert_eq!(cells(&s)[4], json!(["a", "y", 1.0]));
        let g = unstack(&s, "columna", "valor", &[]).unwrap();
        assert_eq!(cells(&g), json!([[2.0, 1.0], [null, 2.0], [1.0, 3.0], [2.0, 1.0]]));
        assert!(unstack(&s, "columna", "valor", &["id".into()]).is_err(), "the row a is repeated");
        let d = df!["id" => ["a", "a", "b"], "k" => ["u", "v", "v"], "z" => [1.0, 2.0, 3.0]].unwrap();
        assert_eq!(cells(&unstack(&d, "k", "z", &["id".into()]).unwrap()), json!([["a", 1.0, 2.0], ["b", null, 3.0]]));
    }
}
