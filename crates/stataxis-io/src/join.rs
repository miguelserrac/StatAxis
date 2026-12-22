//! Joins between datasets with a coverage preview.

use stataxis_core::{t, tf};
use crate::convert::{get, page, to_strings};
use crate::polars_err;
use polars::prelude::*;
use serde::Serialize;
use stataxis_core::recipe::{JoinKind, JoinSpec};
use stataxis_core::{Result, StatError};
use std::collections::HashMap;

/// Joins above this size are refused instead of exhausting the memory.
const MAX_ROWS: usize = 20_000_000;

fn keys(df: &DataFrame, on: &[String]) -> Result<Vec<Option<String>>> {
    let cols: Vec<Vec<Option<String>>> = on.iter().map(|n| to_strings(get(df, n)?)).collect::<Result<_>>()?;
    Ok((0..df.height())
        .map(|r| {
            let mut key = String::new();
            for c in &cols {
                key.push_str(c[r].as_deref()?);
                key.push('\u{1f}');
            }
            Some(key)
        })
        .collect())
}

struct Matches {
    pairs: Vec<(IdxSize, IdxSize)>,
    left_only: Vec<IdxSize>,
    right_only: Vec<IdxSize>,
}

fn matches(left: &DataFrame, right: &DataFrame, spec: &JoinSpec) -> Result<Matches> {
    if spec.left_on.is_empty() || spec.left_on.len() != spec.right_on.len() {
        return Err(StatError::invalid(t!("Elige el mismo número de columnas clave en ambos conjuntos.")));
    }
    let (lk, rk) = (keys(left, &spec.left_on)?, keys(right, &spec.right_on)?);
    let mut index: HashMap<&str, Vec<IdxSize>> = HashMap::new();
    for (i, k) in rk.iter().enumerate() {
        if let Some(k) = k {
            index.entry(k).or_default().push(i as IdxSize);
        }
    }
    let total: usize = lk.iter().flatten().filter_map(|k| index.get(k.as_str()).map(Vec::len)).sum();
    if total > MAX_ROWS {
        return Err(StatError::invalid(tf!("La unión generaría {} filas: las claves se repiten en ambos lados. Agrega o elimina duplicados antes de unir.", total)));
    }
    let mut out = Matches {
        pairs: Vec::with_capacity(total),
        left_only: vec![],
        right_only: vec![],
    };
    let mut seen = vec![false; right.height()];
    for (i, k) in lk.iter().enumerate() {
        match k.as_deref().and_then(|k| index.get(k)) {
            Some(rows) => {
                for r in rows {
                    seen[*r as usize] = true;
                    out.pairs.push((i as IdxSize, *r));
                }
            }
            None => out.left_only.push(i as IdxSize),
        }
    }
    out.right_only = (0..right.height()).filter(|i| !seen[*i]).map(|i| i as IdxSize).collect();
    Ok(out)
}

fn take(c: &Column, idx: &[Option<IdxSize>]) -> Result<Column> {
    let ca = IdxCa::from_iter_options("i".into(), idx.iter().copied());
    c.take(&ca).map_err(polars_err)
}

pub fn join(left: &DataFrame, right: &DataFrame, spec: &JoinSpec) -> Result<DataFrame> {
    let m = matches(left, right, spec)?;
    if spec.kind == JoinKind::Anti {
        let idx: Vec<Option<IdxSize>> = m.left_only.iter().map(|i| Some(*i)).collect();
        let cols = left.columns().iter().map(|c| take(c, &idx)).collect::<Result<Vec<_>>>()?;
        return DataFrame::new(idx.len(), cols).map_err(polars_err);
    }
    let mut rows: Vec<(Option<IdxSize>, Option<IdxSize>)> = m.pairs.iter().map(|(l, r)| (Some(*l), Some(*r))).collect();
    if spec.kind != JoinKind::Inner {
        rows.extend(m.left_only.iter().map(|i| (Some(*i), None)));
        // Keeps the order of the left dataset.
        rows.sort_by_key(|r| r.0);
    }
    if spec.kind == JoinKind::Outer {
        rows.extend(m.right_only.iter().map(|i| (None, Some(*i))));
    }
    let li: Vec<Option<IdxSize>> = rows.iter().map(|r| r.0).collect();
    let ri: Vec<Option<IdxSize>> = rows.iter().map(|r| r.1).collect();
    let mut cols = Vec::new();
    for c in left.columns() {
        let mut taken = take(c, &li)?;
        // Outer joins complete the key with the value of the right side.
        if spec.kind == JoinKind::Outer {
            if let Some(k) = spec.left_on.iter().position(|n| n == c.name().as_str()) {
                let other = take(right.column(&spec.right_on[k]).map_err(polars_err)?, &ri)?
                    .cast(c.dtype())
                    .map_err(polars_err)?;
                let mask = taken.is_not_null();
                taken = taken.zip_with(&mask, &other).map_err(polars_err)?;
            }
        }
        cols.push(taken);
    }
    for c in right.columns() {
        if spec.right_on.iter().any(|n| n == c.name().as_str()) {
            continue;
        }
        let mut taken = take(c, &ri)?;
        let mut name = c.name().to_string();
        while left.column(&name).is_ok() {
            name.push_str("_der");
        }
        taken.rename(name.into());
        cols.push(taken);
    }
    DataFrame::new(rows.len(), cols).map_err(polars_err)
}

#[derive(Debug, Serialize)]
pub struct JoinPreview {
    pub result_rows: usize,
    pub left_rows: usize,
    pub right_rows: usize,
    pub left_matched: usize,
    pub right_matched: usize,
    pub columns: Vec<String>,
    pub sample: Vec<Vec<serde_json::Value>>,
    /// Left rows without a counterpart.
    pub unmatched_left_columns: Vec<String>,
    pub unmatched_left: Vec<Vec<serde_json::Value>>,
    pub unmatched_right_columns: Vec<String>,
    pub unmatched_right: Vec<Vec<serde_json::Value>>,
}

pub fn preview(left: &DataFrame, right: &DataFrame, spec: &JoinSpec, rows: usize) -> Result<JoinPreview> {
    let m = matches(left, right, spec)?;
    let result = join(left, right, spec)?;
    let names = |df: &DataFrame| df.get_column_names().iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let pick = |df: &DataFrame, idx: &[IdxSize]| {
        let idx: Vec<Option<IdxSize>> = idx.iter().take(rows).map(|i| Some(*i)).collect();
        let cols = df.columns().iter().map(|c| take(c, &idx)).collect::<Result<Vec<_>>>()?;
        page(&DataFrame::new(idx.len(), cols).map_err(polars_err)?, 0, rows)
    };
    Ok(JoinPreview {
        result_rows: result.height(),
        left_rows: left.height(),
        right_rows: right.height(),
        left_matched: left.height() - m.left_only.len(),
        right_matched: right.height() - m.right_only.len(),
        columns: names(&result),
        sample: page(&result, 0, rows)?,
        unmatched_left_columns: names(left),
        unmatched_left: pick(left, &m.left_only)?,
        unmatched_right_columns: names(right),
        unmatched_right: pick(right, &m.right_only)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::to_f64;

    fn frames() -> (DataFrame, DataFrame) {
        let l = df!["id" => [1i64, 2, 3, 4], "x" => [10.0, 20.0, 30.0, 40.0]].unwrap();
        let r = df!["clave" => [2i64, 2, 4, 9], "x" => [1.0, 2.0, 3.0, 4.0]].unwrap();
        (l, r)
    }

    fn spec(kind: JoinKind) -> JoinSpec {
        JoinSpec { kind, left_on: vec!["id".into()], right_on: vec!["clave".into()] }
    }

    #[test]
    fn four_kinds() {
        let (l, r) = frames();
        let rows = |k| join(&l, &r, &spec(k)).unwrap().height();
        assert_eq!([rows(JoinKind::Inner), rows(JoinKind::Left), rows(JoinKind::Outer), rows(JoinKind::Anti)], [3, 5, 6, 2]);
        let outer = join(&l, &r, &spec(JoinKind::Outer)).unwrap();
        let ids = to_f64(get(&outer, "id").unwrap()).unwrap();
        assert_eq!(ids, [1.0, 2.0, 2.0, 3.0, 4.0, 9.0]);
        assert_eq!(outer.get_column_names().iter().map(|s| s.as_str()).collect::<Vec<_>>(), ["id", "x", "x_der"]);
    }

    #[test]
    fn preview_reports_coverage() {
        let (l, r) = frames();
        let p = preview(&l, &r, &spec(JoinKind::Inner), 10).unwrap();
        assert_eq!((p.left_matched, p.right_matched, p.result_rows), (2, 3, 3));
        assert_eq!((p.unmatched_left.len(), p.unmatched_right.len()), (2, 1));
        assert!(preview(&l, &r, &JoinSpec { kind: JoinKind::Inner, left_on: vec![], right_on: vec![] }, 5).is_err());
    }
}
