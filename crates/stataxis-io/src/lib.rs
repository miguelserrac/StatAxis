//! Data ingestion, profiling, joins, transformation recipes and samples.

pub mod convert;
pub mod datasets;
pub mod excel;
pub mod join;
pub mod load;
pub mod profile;
pub mod recipe;
pub mod sqlite;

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

/// Approximate heap size of a dataset, used by the memory budget.
pub fn estimated_bytes(df: &DataFrame) -> usize {
    df.estimated_size()
}
