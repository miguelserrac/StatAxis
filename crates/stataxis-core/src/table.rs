//! Lightweight columnar container consumed by the numeric crates.

use crate::{Result, StatError};
use std::collections::{BTreeMap, HashMap};

/// Marker used for missing categories.
pub const NULL_CODE: u32 = u32::MAX;

#[derive(Debug, Clone, PartialEq)]
pub enum ColumnData {
    /// Missing values are NaN.
    Numeric(Vec<f64>),
    /// Dictionary-encoded text; missing values are [`NULL_CODE`].
    Categorical { codes: Vec<u32>, levels: Vec<String> },
    /// Milliseconds since the Unix epoch.
    Datetime(Vec<Option<i64>>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub name: String,
    pub data: ColumnData,
}

impl Column {
    pub fn numeric(name: impl Into<String>, values: Vec<f64>) -> Self {
        Self {
            name: name.into(),
            data: ColumnData::Numeric(values),
        }
    }

    pub fn text<S: AsRef<str>>(name: impl Into<String>, values: &[Option<S>]) -> Self {
        let mut index: HashMap<&str, u32> = HashMap::new();
        let mut levels = Vec::new();
        let codes = values
            .iter()
            .map(|v| match v {
                None => NULL_CODE,
                Some(s) => *index.entry(s.as_ref()).or_insert_with(|| {
                    levels.push(s.as_ref().to_string());
                    (levels.len() - 1) as u32
                }),
            })
            .collect();
        Self {
            name: name.into(),
            data: ColumnData::Categorical { codes, levels },
        }
    }

    pub fn len(&self) -> usize {
        match &self.data {
            ColumnData::Numeric(v) => v.len(),
            ColumnData::Categorical { codes, .. } => codes.len(),
            ColumnData::Datetime(v) => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Grouping variable with ordered levels.
#[derive(Debug, Clone, PartialEq)]
pub struct Factor {
    pub codes: Vec<Option<usize>>,
    pub levels: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    pub columns: Vec<Column>,
    /// Rows of the dataset kept by a selection; all of them when it is absent.
    pub rows: Option<Vec<usize>>,
}

impl Table {
    pub fn new(columns: Vec<Column>) -> Self {
        Self { columns, rows: None }
    }

    /// Number, counted from one, of a row in the dataset it comes from.
    pub fn row_number(&self, row: usize) -> usize {
        self.rows.as_ref().and_then(|r| r.get(row).copied()).unwrap_or(row) + 1
    }

    pub fn n_rows(&self) -> usize {
        self.columns.first().map_or(0, Column::len)
    }

    pub fn column(&self, name: &str) -> Result<&Column> {
        self.columns
            .iter()
            .find(|c| c.name == name)
            .ok_or_else(|| StatError::ColumnNotFound(name.into()))
    }

    pub fn has(&self, name: &str) -> bool {
        self.columns.iter().any(|c| c.name == name)
    }

    pub fn numeric(&self, name: &str) -> Result<&[f64]> {
        match &self.column(name)?.data {
            ColumnData::Numeric(v) => Ok(v),
            _ => Err(StatError::NotNumeric(name.into())),
        }
    }

    /// Finite values of a numeric column.
    pub fn numeric_clean(&self, name: &str) -> Result<Vec<f64>> {
        Ok(self
            .numeric(name)?
            .iter()
            .copied()
            .filter(|v| v.is_finite())
            .collect())
    }

    /// Interprets any column as a factor. Levels are sorted, numerically when
    /// the column is numeric.
    pub fn factor(&self, name: &str) -> Result<Factor> {
        match &self.column(name)?.data {
            ColumnData::Categorical { codes, levels } => {
                let mut order: Vec<usize> = (0..levels.len()).collect();
                order.sort_by(|a, b| levels[*a].cmp(&levels[*b]));
                let mut used = vec![false; levels.len()];
                for c in codes.iter().filter(|c| **c != NULL_CODE) {
                    used[*c as usize] = true;
                }
                order.retain(|i| used[*i]);
                let mut rank = vec![0usize; levels.len()];
                for (r, i) in order.iter().enumerate() {
                    rank[*i] = r;
                }
                Ok(Factor {
                    codes: codes
                        .iter()
                        .map(|c| (*c != NULL_CODE).then(|| rank[*c as usize]))
                        .collect(),
                    levels: order.into_iter().map(|i| levels[i].clone()).collect(),
                })
            }
            ColumnData::Numeric(v) => Ok(factor_from_keys(
                v.iter().map(|x| x.is_finite().then_some(OrdF64(*x))),
                |k| {
                    if k.0.fract() == 0.0 && k.0.abs() < 1e15 {
                        format!("{}", k.0 as i64)
                    } else {
                        k.0.to_string()
                    }
                },
            )),
            ColumnData::Datetime(v) => {
                Ok(factor_from_keys(v.iter().copied(), |ms| iso_date(*ms)))
            }
        }
    }

    /// Splits a numeric column by the levels of a factor, dropping missing values.
    pub fn grouped(&self, value: &str, group: &str) -> Result<Vec<(String, Vec<f64>)>> {
        let values = self.numeric(value)?;
        let factor = self.factor(group)?;
        let mut groups: Vec<(String, Vec<f64>)> =
            factor.levels.iter().map(|l| (l.clone(), Vec::new())).collect();
        for (v, code) in values.iter().zip(&factor.codes) {
            if let (true, Some(c)) = (v.is_finite(), code) {
                groups[*c].1.push(*v);
            }
        }
        groups.retain(|g| !g.1.is_empty());
        Ok(groups)
    }

    /// Rows for which every listed numeric column is finite, as columns.
    pub fn complete_numeric(&self, names: &[String]) -> Result<Vec<Vec<f64>>> {
        let cols: Vec<&[f64]> = names.iter().map(|n| self.numeric(n)).collect::<Result<_>>()?;
        let mut out = vec![Vec::with_capacity(self.n_rows()); cols.len()];
        for r in 0..self.n_rows() {
            if cols.iter().all(|c| c[r].is_finite()) {
                for (o, c) in out.iter_mut().zip(&cols) {
                    o.push(c[r]);
                }
            }
        }
        Ok(out)
    }
}

#[derive(Clone, Copy, PartialEq)]
struct OrdF64(f64);
impl Eq for OrdF64 {}
impl PartialOrd for OrdF64 {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for OrdF64 {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

fn factor_from_keys<K: Ord + Copy>(
    keys: impl Iterator<Item = Option<K>>,
    label: impl Fn(&K) -> String,
) -> Factor {
    let keys: Vec<Option<K>> = keys.collect();
    let mut index: BTreeMap<K, usize> = keys.iter().flatten().map(|k| (*k, 0)).collect();
    for (i, v) in index.values_mut().enumerate() {
        *v = i;
    }
    Factor {
        codes: keys.iter().map(|k| k.map(|k| index[&k])).collect(),
        levels: index.keys().map(label).collect(),
    }
}

/// `YYYY-MM-DD` (with time when it is not midnight) from epoch milliseconds.
pub fn iso_date(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000) / 1000;
    // Civil-from-days algorithm (proleptic Gregorian calendar).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    if rem == 0 {
        format!("{y:04}-{m:02}-{d:02}")
    } else {
        format!(
            "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
            rem / 3600,
            rem % 3600 / 60,
            rem % 60
        )
    }
}

/// Epoch milliseconds for a civil date.
pub fn epoch_ms(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146_097 + doe - 719_468) * 86_400_000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factor_levels_are_sorted() {
        let t = Table::new(vec![
            Column::text("g", &[Some("b"), Some("a"), None, Some("b")]),
            Column::numeric("n", vec![10.0, 9.0, f64::NAN, 10.0]),
        ]);
        let f = t.factor("g").unwrap();
        assert_eq!(f.levels, ["a", "b"]);
        assert_eq!(f.codes, [Some(1), Some(0), None, Some(1)]);
        assert_eq!(t.factor("n").unwrap().levels, ["9", "10"]);
        let g = t.grouped("n", "g").unwrap();
        assert_eq!(g, [("a".into(), vec![9.0]), ("b".into(), vec![10.0, 10.0])]);
        assert!(matches!(t.numeric("g"), Err(StatError::NotNumeric(_))));
        assert!(matches!(t.numeric("zz"), Err(StatError::ColumnNotFound(_))));
    }

    #[test]
    fn dates_round_trip() {
        assert_eq!(epoch_ms(1970, 1, 1), 0);
        for (y, m, d) in [(2024, 2, 29), (1969, 12, 31), (2000, 3, 1), (2026, 1, 1)] {
            assert_eq!(iso_date(epoch_ms(y, m, d)), format!("{y:04}-{m:02}-{d:02}"));
        }
        assert_eq!(iso_date(3_661_000), "1970-01-01 01:01:01");
    }
}
