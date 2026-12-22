//! Instant column profiling for the data grid headers.

use crate::convert::{get, kind_of, to_epoch_ms, to_f64, to_strings, ColumnKind};
use polars::prelude::DataFrame;
use rayon::prelude::*;
use serde::Serialize;
use stataxis_core::table::iso_date;
use stataxis_core::Result;
use stataxis_stats::descriptive::{histogram, iqr_outliers, mean, quantile_sorted, shape, sorted, std_dev};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ColumnSchema {
    pub name: String,
    pub kind: ColumnKind,
}

#[derive(Debug, Clone, Serialize)]
pub struct NumericProfile {
    pub mean: f64,
    pub median: f64,
    pub std: f64,
    pub iqr: f64,
    pub skewness: Option<f64>,
    pub kurtosis: Option<f64>,
    pub min: f64,
    pub p05: f64,
    pub q1: f64,
    pub q3: f64,
    pub p95: f64,
    pub max: f64,
    pub outliers_iqr: usize,
    pub outliers_z: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ColumnProfile {
    pub name: String,
    pub kind: ColumnKind,
    pub nulls: usize,
    pub null_share: f64,
    pub distinct: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub numeric: Option<NumericProfile>,
    /// Histogram bins for numbers and dates, frequencies for categories.
    pub bins: Vec<f64>,
    pub bin_labels: Vec<String>,
}

pub fn schema(df: &DataFrame) -> Vec<ColumnSchema> {
    df.columns()
        .iter()
        .map(|c| ColumnSchema {
            name: c.name().to_string(),
            kind: kind_of(c.dtype()),
        })
        .collect()
}

pub fn profile(df: &DataFrame) -> Result<Vec<ColumnProfile>> {
    let names: Vec<String> = df.get_column_names().iter().map(|n| n.to_string()).collect();
    names.par_iter().map(|n| profile_column(df, n)).collect()
}

fn distinct(sorted: &[f64]) -> usize {
    sorted.windows(2).filter(|w| w[0] != w[1]).count() + usize::from(!sorted.is_empty())
}

pub fn profile_column(df: &DataFrame, name: &str) -> Result<ColumnProfile> {
    let s = get(df, name)?;
    let n = s.len();
    let kind = kind_of(s.dtype());
    let mut out = ColumnProfile {
        name: name.into(),
        kind,
        nulls: 0,
        null_share: 0.0,
        distinct: 0,
        numeric: None,
        bins: vec![],
        bin_labels: vec![],
    };
    let present = match kind {
        ColumnKind::Number | ColumnKind::Integer => {
            let v: Vec<f64> = to_f64(s)?.into_iter().filter(|x| x.is_finite()).collect();
            if !v.is_empty() {
                let v = sorted(&v);
                let (m, sd) = (mean(&v), std_dev(&v));
                let (skew, kurt) = shape(&v);
                let q = |p| quantile_sorted(&v, p);
                out.distinct = distinct(&v);
                out.numeric = Some(NumericProfile {
                    mean: m,
                    median: q(0.5),
                    std: if sd.is_finite() { sd } else { 0.0 },
                    iqr: q(0.75) - q(0.25),
                    skewness: skew.is_finite().then_some(skew),
                    kurtosis: kurt.is_finite().then_some(kurt),
                    min: v[0],
                    p05: q(0.05),
                    q1: q(0.25),
                    q3: q(0.75),
                    p95: q(0.95),
                    max: v[v.len() - 1],
                    outliers_iqr: iqr_outliers(&v),
                    outliers_z: v.iter().filter(|x| sd > 0.0 && ((*x - m) / sd).abs() > 3.0).count(),
                });
                let (edges, counts) = histogram(&v, Some(24));
                out.bin_labels = edges
                    .windows(2)
                    .map(|e| format!("{} – {}", stataxis_core::format::auto(e[0]), stataxis_core::format::auto(e[1])))
                    .collect();
                out.bins = counts;
            }
            v.len()
        }
        ColumnKind::Date => {
            let v: Vec<f64> = to_epoch_ms(s)?.into_iter().flatten().map(|x| x as f64).collect();
            if !v.is_empty() {
                out.distinct = distinct(&sorted(&v));
                let (edges, counts) = histogram(&v, Some(24));
                out.bin_labels = edges.windows(2).map(|e| iso_date((e[0] / 86_400_000.0).floor() as i64 * 86_400_000)).collect();
                out.bins = counts;
            }
            v.len()
        }
        ColumnKind::Text | ColumnKind::Boolean => {
            let v = to_strings(s)?;
            let mut counts: HashMap<&str, usize> = HashMap::new();
            for x in v.iter().flatten() {
                *counts.entry(x).or_default() += 1;
            }
            let mut top: Vec<(&str, usize)> = counts.iter().map(|(k, c)| (*k, *c)).collect();
            top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
            out.distinct = top.len();
            for (k, c) in top.iter().take(12) {
                out.bin_labels.push(k.chars().take(60).collect());
                out.bins.push(*c as f64);
            }
            v.iter().flatten().count()
        }
    };
    out.nulls = n - present;
    out.null_share = out.nulls as f64 / n.max(1) as f64;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use polars::prelude::*;

    #[test]
    fn profiles_every_kind() {
        let mut x: Vec<Option<f64>> = (0..50).map(|i| Some(f64::from(i))).collect();
        x.push(None);
        x.push(Some(1_000.0));
        let g: Vec<&str> = (0..52).map(|i| if i % 3 == 0 { "a" } else { "b" }).collect();
        let df = df!["x" => x, "g" => g, "vacia" => vec![None::<&str>; 52]].unwrap();
        let p = profile(&df).unwrap();
        let n = p[0].numeric.as_ref().unwrap();
        assert_eq!((p[0].nulls, p[0].distinct, n.outliers_iqr, n.outliers_z), (1, 51, 1, 1));
        assert_eq!(p[0].bins.iter().sum::<f64>(), 51.0);
        assert_eq!((p[1].distinct, p[1].bin_labels[0].as_str(), p[1].bins[0]), (2, "b", 34.0));
        assert_eq!((p[2].null_share, p[2].distinct), (1.0, 0));
    }
}
