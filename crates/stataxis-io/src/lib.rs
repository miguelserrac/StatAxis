//! Data ingestion, profiling, joins, transformation recipes and samples.

pub mod convert;
pub mod datasets;
pub mod edit;
pub mod excel;
pub mod export;
pub mod formula;
pub mod join;
pub mod load;
pub mod profile;
pub mod recipe;
pub mod reshape;
pub mod sqlite;
pub mod values;

pub use polars::prelude::DataFrame;

use polars::prelude::PolarsError;
use stataxis_core::StatError;

pub(crate) fn polars_err(e: PolarsError) -> StatError {
    match e {
        PolarsError::ColumnNotFound(m) => StatError::ColumnNotFound(m.to_string()),
        PolarsError::IO { error, .. } => StatError::io("datos", error),
        other => StatError::Parse(other.to_string()),
    }
}

pub fn numeric_series(name: &str, values: Vec<Option<f64>>) -> polars::prelude::Series {
    polars::prelude::NamedFrom::new(name.into(), values)
}

/// Adds a column, or replaces the one with the same name.
pub fn set_column(df: &DataFrame, s: polars::prelude::Series) -> stataxis_core::Result<DataFrame> {
    let mut out = df.clone();
    out.with_column(s.into()).map_err(polars_err)?;
    Ok(out)
}

/// Approximate heap size of a dataset, used by the memory budget.
pub fn estimated_bytes(df: &DataFrame) -> usize {
    df.estimated_size()
}
