//! Conversions between Polars frames and the numeric containers.

use stataxis_core::t;
use crate::polars_err;
use polars::prelude::*;
use serde::Serialize;
use stataxis_core::table::{iso_date, Column as CoreColumn, ColumnData, Table};
use stataxis_core::{Result, StatError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnKind {
    Number,
    Integer,
    Text,
    Boolean,
    Date,
}

pub fn kind_of(dtype: &DataType) -> ColumnKind {
    match dtype {
        DataType::Boolean => ColumnKind::Boolean,
        DataType::Date | DataType::Datetime(_, _) => ColumnKind::Date,
        d if d.is_integer() => ColumnKind::Integer,
        d if d.is_primitive_numeric() => ColumnKind::Number,
        _ => ColumnKind::Text,
    }
}

pub fn get<'a>(df: &'a DataFrame, name: &str) -> Result<&'a Series> {
    df.column(name)
        .map(|c| c.as_materialized_series())
        .map_err(|_| StatError::ColumnNotFound(name.into()))
}

/// Numeric values with NaN for missing entries.
pub fn to_f64(s: &Series) -> Result<Vec<f64>> {
    if !matches!(kind_of(s.dtype()), ColumnKind::Number | ColumnKind::Integer) {
        return Err(StatError::NotNumeric(s.name().to_string()));
    }
    let c = s.cast(&DataType::Float64).map_err(polars_err)?;
    let c = c.f64().map_err(polars_err)?;
    Ok(c.iter().map(|v| v.unwrap_or(f64::NAN)).collect())
}

/// Epoch milliseconds of a date column.
pub fn to_epoch_ms(s: &Series) -> Result<Vec<Option<i64>>> {
    let c = s
        .cast(&DataType::Datetime(TimeUnit::Milliseconds, None))
        .and_then(|c| c.cast(&DataType::Int64))
        .map_err(polars_err)?;
    Ok(c.i64().map_err(polars_err)?.iter().collect())
}

pub fn to_strings(s: &Series) -> Result<Vec<Option<String>>> {
    match kind_of(s.dtype()) {
        ColumnKind::Date => Ok(to_epoch_ms(s)?.into_iter().map(|v| v.map(iso_date)).collect()),
        ColumnKind::Boolean => Ok(s
            .bool()
            .map_err(polars_err)?
            .iter()
            .map(|v| v.map(|b| if b { t!("Sí") } else { t!("No") }.to_string()))
            .collect()),
        _ => {
            let c = s.cast(&DataType::String).map_err(polars_err)?;
            Ok(c.str()
                .map_err(polars_err)?
                .iter()
                .map(|v| v.map(str::to_string))
                .collect())
        }
    }
}

pub fn to_column(s: &Series) -> Result<CoreColumn> {
    let name = s.name().to_string();
    match kind_of(s.dtype()) {
        ColumnKind::Number | ColumnKind::Integer => Ok(CoreColumn::numeric(name, to_f64(s)?)),
        ColumnKind::Date => Ok(CoreColumn {
            name,
            data: ColumnData::Datetime(to_epoch_ms(s)?),
        }),
        ColumnKind::Text if s.dtype() == &DataType::String => {
            // Borrowed values avoid allocating one string per row.
            let v: Vec<Option<&str>> = s.str().map_err(polars_err)?.iter().collect();
            Ok(CoreColumn::text(name, &v))
        }
        _ => Ok(CoreColumn::text(name, &to_strings(s)?)),
    }
}

/// Extracts the requested columns; every column when `names` is empty.
pub fn to_table(df: &DataFrame, names: &[String]) -> Result<Table> {
    let columns = if names.is_empty() {
        df.columns()
            .iter()
            .map(|c| to_column(c.as_materialized_series()))
            .collect::<Result<_>>()?
    } else {
        let mut unique: Vec<&String> = Vec::new();
        for n in names {
            if !unique.contains(&n) {
                unique.push(n);
            }
        }
        unique.into_iter().map(|n| to_column(get(df, n)?)).collect::<Result<_>>()?
    };
    Ok(Table::new(columns))
}

/// Builds a frame from core columns.
pub fn from_table(table: &Table) -> Result<DataFrame> {
    let columns = table
        .columns
        .iter()
        .map(|c| {
            let name = PlSmallStr::from(c.name.as_str());
            Ok(match &c.data {
                ColumnData::Numeric(v) => {
                    let integral = v.iter().all(|x| x.is_nan() || (x.fract() == 0.0 && x.abs() < 9e15));
                    if integral {
                        let v: Vec<Option<i64>> = v.iter().map(|x| x.is_finite().then_some(*x as i64)).collect();
                        Series::new(name, v)
                    } else {
                        let v: Vec<Option<f64>> = v.iter().map(|x| x.is_finite().then_some(*x)).collect();
                        Series::new(name, v)
                    }
                }
                ColumnData::Categorical { codes, levels } => {
                    let v: Vec<Option<&str>> = codes.iter().map(|c| levels.get(*c as usize).map(String::as_str)).collect();
                    Series::new(name, v)
                }
                ColumnData::Datetime(v) => {
                    let s = Series::new(name, v.clone())
                        .cast(&DataType::Datetime(TimeUnit::Milliseconds, None))
                        .map_err(polars_err)?;
                    if v.iter().flatten().all(|ms| ms % 86_400_000 == 0) {
                        s.cast(&DataType::Date).map_err(polars_err)?
                    } else {
                        s
                    }
                }
            }
            .into())
        })
        .collect::<Result<Vec<Column>>>()?;
    DataFrame::new(table.n_rows(), columns).map_err(polars_err)
}

/// One page of rows as JSON cells, for the virtualised grid.
pub fn page(df: &DataFrame, offset: usize, limit: usize) -> Result<Vec<Vec<serde_json::Value>>> {
    let slice = df.slice(offset as i64, limit.min(1_000));
    let columns: Vec<Vec<serde_json::Value>> = slice
        .columns()
        .iter()
        .map(|c| {
            let s = c.as_materialized_series();
            Ok(match kind_of(s.dtype()) {
                ColumnKind::Number | ColumnKind::Integer => to_f64(s)?
                    .into_iter()
                    .map(|v| if v.is_finite() { serde_json::json!(v) } else { serde_json::Value::Null })
                    .collect(),
                _ => to_strings(s)?.into_iter().map(serde_json::Value::from).collect(),
            })
        })
        .collect::<Result<_>>()?;
    Ok((0..slice.height())
        .map(|r| columns.iter().map(|c| c[r].clone()).collect())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_preserves_values_and_missing() {
        let t = Table::new(vec![
            CoreColumn::numeric("x", vec![1.5, f64::NAN, 3.0]),
            CoreColumn::text("g", &[Some("a"), None, Some("b")]),
            CoreColumn { name: "d".into(), data: ColumnData::Datetime(vec![Some(0), None, Some(86_400_000)]) },
        ]);
        let df = from_table(&t).unwrap();
        assert_eq!(kind_of(get(&df, "d").unwrap().dtype()), ColumnKind::Date);
        let back = to_table(&df, &[]).unwrap();
        assert!(back.numeric("x").unwrap()[1].is_nan());
        assert_eq!(back.columns[1], t.columns[1]);
        assert_eq!(back.columns[2], t.columns[2]);
        let p = page(&df, 1, 10).unwrap();
        assert_eq!(p.len(), 2);
        assert!(p[0][0].is_null() && p[1][2] == "1970-01-02");
        assert!(matches!(to_table(&df, &["zz".into()]), Err(StatError::ColumnNotFound(_))));
    }
}
