//! Applies transformation recipes without touching the source.

use crate::convert::{get, kind_of, to_f64, to_strings, ColumnKind};
use crate::polars_err;
use polars::prelude::*;
use stataxis_core::expr::Expression;
use stataxis_core::recipe::{Comparison, ImputeMethod, MathFunction, TargetType};
use stataxis_core::{Result, StatError, TransformStep};
use std::collections::HashMap;

/// Applies the steps in order. The error names the step that failed.
pub fn apply(df: &DataFrame, steps: &[TransformStep]) -> Result<DataFrame> {
    let mut out = df.clone();
    for (i, step) in steps.iter().enumerate() {
        out = apply_step(&out, step).map_err(|e| match e {
            StatError::Cancelled => e,
            e => StatError::invalid(format!("Paso {} de la receta ({}): {e}", i + 1, step.describe())),
        })?;
    }
    Ok(out)
}

fn set(df: &DataFrame, s: Series) -> Result<DataFrame> {
    let mut out = df.clone();
    out.with_column(s.into()).map_err(polars_err)?;
    Ok(out)
}

fn floats(name: &str, v: impl Iterator<Item = f64>) -> Series {
    Series::new(name.into(), v.map(|x| x.is_finite().then_some(x)).collect::<Vec<_>>())
}

fn number(value: &serde_json::Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|s| s.trim().replace(',', ".").parse().ok()))
}

fn text(value: &serde_json::Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), str::to_string)
}

fn apply_step(df: &DataFrame, step: &TransformStep) -> Result<DataFrame> {
    match step {
        TransformStep::Filter { column, cmp, value } => {
            let mask = filter_mask(get(df, column)?, *cmp, value)?;
            let kept = df.filter(&BooleanChunked::from_iter_values("m".into(), mask.into_iter())).map_err(polars_err)?;
            if kept.height() == 0 {
                return Err(StatError::invalid("el filtro no deja ninguna fila."));
            }
            Ok(kept)
        }
        TransformStep::Impute { column, method, value } => impute(df, column, *method, value),
        TransformStep::Math { column, function, output } => {
            let v = to_f64(get(df, column)?)?;
            let name = output.as_deref().unwrap_or(column);
            let ok: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
            if ok.is_empty() {
                return Err(StatError::insufficient("la transformación", 1, 0));
            }
            let min = ok.iter().copied().fold(f64::INFINITY, f64::min);
            let max = ok.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let s = match function {
                MathFunction::Log if min <= 0.0 => {
                    return Err(StatError::invalid("el logaritmo exige valores positivos."));
                }
                MathFunction::Sqrt if min < 0.0 => {
                    return Err(StatError::invalid("la raíz cuadrada exige valores no negativos."));
                }
                MathFunction::Zscore | MathFunction::Minmax if min == max => {
                    return Err(StatError::invalid("la columna es constante y no se puede escalar."));
                }
                MathFunction::Log => floats(name, v.iter().map(|x| x.ln())),
                MathFunction::Sqrt => floats(name, v.iter().map(|x| x.sqrt())),
                MathFunction::Zscore => {
                    let m = stataxis_stats::descriptive::mean(&ok);
                    let sd = stataxis_stats::descriptive::std_dev(&ok);
                    floats(name, v.iter().map(|x| (x - m) / sd))
                }
                MathFunction::Minmax => floats(name, v.iter().map(|x| (x - min) / (max - min))),
            };
            set(df, s)
        }
        TransformStep::Cast { column, to } => {
            let s = get(df, column)?;
            let out = match to {
                TargetType::Text => Series::new(column.as_str().into(), to_strings(s)?),
                TargetType::Number | TargetType::Integer => {
                    let v: Vec<f64> = match kind_of(s.dtype()) {
                        ColumnKind::Number | ColumnKind::Integer => to_f64(s)?,
                        ColumnKind::Boolean => s
                            .bool()
                            .map_err(polars_err)?
                            .iter()
                            .map(|b| b.map_or(f64::NAN, |b| f64::from(u8::from(b))))
                            .collect(),
                        _ => {
                            let t = to_strings(s)?;
                            let v: Vec<f64> = t.iter().map(|x| x.as_deref().and_then(parse_number).unwrap_or(f64::NAN)).collect();
                            if v.iter().all(|x| x.is_nan()) {
                                return Err(StatError::invalid("ningún valor se puede interpretar como número."));
                            }
                            v
                        }
                    };
                    if *to == TargetType::Integer {
                        Series::new(
                            column.as_str().into(),
                            v.iter().map(|x| x.is_finite().then(|| x.round() as i64)).collect::<Vec<_>>(),
                        )
                    } else {
                        floats(column, v.into_iter())
                    }
                }
                TargetType::Date => {
                    if kind_of(s.dtype()) == ColumnKind::Date {
                        s.cast(&DataType::Date).map_err(polars_err)?
                    } else {
                        let v: Vec<Option<i64>> = to_strings(s)?.iter().map(|x| x.as_deref().and_then(parse_date)).collect();
                        if v.iter().all(Option::is_none) {
                            return Err(StatError::invalid("ningún valor tiene formato de fecha (AAAA-MM-DD o DD/MM/AAAA)."));
                        }
                        Series::new(column.as_str().into(), v)
                            .cast(&DataType::Datetime(TimeUnit::Milliseconds, None))
                            .and_then(|s| s.cast(&DataType::Date))
                            .map_err(polars_err)?
                    }
                }
            };
            set(df, out)
        }
        TransformStep::Derive { name, expression } => {
            if name.trim().is_empty() {
                return Err(StatError::invalid("la columna nueva necesita un nombre."));
            }
            let e = Expression::parse(expression)?;
            let cols: Vec<Vec<f64>> = e.variables().iter().map(|v| to_f64(get(df, v)?)).collect::<Result<_>>()?;
            let mut row = vec![0.0; cols.len()];
            let v: Vec<f64> = (0..df.height())
                .map(|r| {
                    for (slot, c) in row.iter_mut().zip(&cols) {
                        *slot = c[r];
                    }
                    e.eval(&row)
                })
                .collect();
            set(df, floats(name.trim(), v.into_iter()))
        }
        TransformStep::Dedupe { columns } => {
            for c in columns {
                get(df, c)?;
            }
            df.unique_stable((!columns.is_empty()).then_some(columns.as_slice()), UniqueKeepStrategy::First, None)
                .map_err(polars_err)
        }
        TransformStep::Sort { column, descending } => {
            get(df, column)?;
            df.sort(
                [column.as_str()],
                SortMultipleOptions::default()
                    .with_order_descending(*descending)
                    .with_nulls_last(true)
                    .with_maintain_order(true),
            )
            .map_err(polars_err)
        }
        TransformStep::Rename { from, to } => {
            get(df, from)?;
            if to.trim().is_empty() || (from != to && df.column(to).is_ok()) {
                return Err(StatError::invalid("el nombre nuevo está vacío o ya existe."));
            }
            let mut out = df.clone();
            out.rename(from, to.as_str().into()).map_err(polars_err)?;
            Ok(out)
        }
        TransformStep::Drop { columns } => {
            let mut out = df.clone();
            for c in columns {
                get(df, c)?;
                out = out.drop(c).map_err(polars_err)?;
            }
            if out.width() == 0 {
                return Err(StatError::invalid("no se pueden quitar todas las columnas."));
            }
            Ok(out)
        }
    }
}

fn filter_mask(s: &Series, cmp: Comparison, value: &serde_json::Value) -> Result<Vec<bool>> {
    use std::cmp::Ordering;
    match cmp {
        Comparison::IsNull => return Ok(s.is_null().iter().map(|v| v == Some(true)).collect()),
        Comparison::NotNull => return Ok(s.is_not_null().iter().map(|v| v == Some(true)).collect()),
        Comparison::Contains => {
            let needle = text(value).to_lowercase();
            return Ok(to_strings(s)?
                .iter()
                .map(|v| v.as_ref().is_some_and(|v| v.to_lowercase().contains(&needle)))
                .collect());
        }
        _ => {}
    }
    let test = |o: Option<Ordering>| match (cmp, o) {
        (_, None) => false,
        (Comparison::Eq, Some(o)) => o.is_eq(),
        (Comparison::Ne, Some(o)) => o.is_ne(),
        (Comparison::Lt, Some(o)) => o.is_lt(),
        (Comparison::Le, Some(o)) => o.is_le(),
        (Comparison::Gt, Some(o)) => o.is_gt(),
        (_, Some(o)) => o.is_ge(),
    };
    match kind_of(s.dtype()) {
        ColumnKind::Number | ColumnKind::Integer => {
            let t = number(value).ok_or_else(|| StatError::invalid("el valor del filtro debe ser un número."))?;
            Ok(to_f64(s)?.iter().map(|v| test(v.partial_cmp(&t))).collect())
        }
        // ISO dates order correctly as text.
        _ => {
            let t = text(value);
            Ok(to_strings(s)?.iter().map(|v| test(v.as_ref().map(|v| v.as_str().cmp(&t)))).collect())
        }
    }
}

fn impute(df: &DataFrame, column: &str, method: ImputeMethod, value: &serde_json::Value) -> Result<DataFrame> {
    let s = get(df, column)?;
    if matches!(kind_of(s.dtype()), ColumnKind::Number | ColumnKind::Integer) {
        let v = to_f64(s)?;
        let ok: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
        if ok.is_empty() && method != ImputeMethod::Constant {
            return Err(StatError::invalid("la columna no tiene ningún valor con el que imputar."));
        }
        let fill = match method {
            ImputeMethod::Mean => stataxis_stats::descriptive::mean(&ok),
            ImputeMethod::Median => stataxis_stats::descriptive::median(&ok),
            ImputeMethod::Mode => {
                let mut counts: HashMap<u64, usize> = HashMap::new();
                for x in &ok {
                    *counts.entry(x.to_bits()).or_default() += 1;
                }
                counts
                    .into_iter()
                    .map(|(b, c)| (c, f64::from_bits(b)))
                    .max_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)))
                    .map_or(f64::NAN, |x| x.1)
            }
            ImputeMethod::Constant => number(value).ok_or_else(|| StatError::invalid("indica un número para imputar."))?,
        };
        return set(df, floats(column, v.into_iter().map(|x| if x.is_finite() { x } else { fill })));
    }
    let v = to_strings(s)?;
    let fill = match method {
        ImputeMethod::Mode => {
            let mut counts: HashMap<&str, usize> = HashMap::new();
            for x in v.iter().flatten() {
                *counts.entry(x).or_default() += 1;
            }
            counts
                .into_iter()
                .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(a.0)))
                .map(|x| x.0.to_string())
                .ok_or_else(|| StatError::invalid("la columna no tiene ningún valor con el que imputar."))?
        }
        ImputeMethod::Constant => text(value),
        _ => return Err(StatError::NotNumeric(column.into())),
    };
    let filled: Vec<String> = v.into_iter().map(|x| x.unwrap_or_else(|| fill.clone())).collect();
    set(df, Series::new(column.into(), filled))
}

/// Accepts `1234.5`, `1.234,5` and `1,234.5`, with optional currency or percent signs.
fn parse_number(s: &str) -> Option<f64> {
    let t: String = s.chars().filter(|c| !c.is_whitespace() && !"€$£%".contains(*c)).collect();
    let t = match (t.rfind('.'), t.rfind(',')) {
        (Some(d), Some(c)) if c > d => t.replace('.', "").replace(',', "."),
        (Some(_), Some(_)) => t.replace(',', ""),
        (None, Some(_)) if t.matches(',').count() == 1 => t.replace(',', "."),
        (None, Some(_)) => t.replace(',', ""),
        _ => t,
    };
    t.parse().ok()
}

fn parse_date(s: &str) -> Option<i64> {
    let day = s.trim().split([' ', 'T']).next()?;
    let parts: Vec<&str> = day.split(['-', '/', '.']).collect();
    let [a, b, c] = parts[..] else { return None };
    let (y, m, d) = if a.len() == 4 { (a, b, c) } else { (c, b, a) };
    let (y, m, d): (i64, i64, i64) = (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?);
    let ms = stataxis_core::table::epoch_ms(y, m, d);
    // Rejects dates such as 31 February, which would roll over.
    ((1..=12).contains(&m) && stataxis_core::table::iso_date(ms) == format!("{y:04}-{m:02}-{d:02}")).then_some(ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn frame() -> DataFrame {
        df![
            "g" => [Some("a"), Some("b"), None, Some("a")],
            "x" => [Some(1.0), None, Some(4.0), Some(1.0)],
            "t" => ["1.234,5", "2", "x", "1.234,5"],
            "f" => ["31/12/2024", "2024-01-15", "31/02/2024", "31/12/2024"],
        ]
        .unwrap()
    }

    fn step(v: serde_json::Value) -> TransformStep {
        serde_json::from_value(v).unwrap()
    }

    fn run(v: serde_json::Value) -> Result<DataFrame> {
        apply(&frame(), &[step(v)])
    }

    fn nums(df: &DataFrame, c: &str) -> Vec<f64> {
        to_f64(get(df, c).unwrap()).unwrap()
    }

    #[test]
    fn filters() {
        assert_eq!(run(json!({"op":"filter","column":"x","cmp":"gt","value":2})).unwrap().height(), 1);
        assert_eq!(run(json!({"op":"filter","column":"g","cmp":"eq","value":"a"})).unwrap().height(), 2);
        assert_eq!(run(json!({"op":"filter","column":"g","cmp":"is_null"})).unwrap().height(), 1);
        assert!(run(json!({"op":"filter","column":"x","cmp":"gt","value":99})).is_err());
        assert!(run(json!({"op":"filter","column":"nope","cmp":"gt","value":99})).is_err());
    }

    #[test]
    fn imputation() {
        assert_eq!(nums(&run(json!({"op":"impute","column":"x","method":"mean"})).unwrap(), "x")[1], 2.0);
        assert_eq!(nums(&run(json!({"op":"impute","column":"x","method":"median"})).unwrap(), "x")[1], 1.0);
        assert_eq!(nums(&run(json!({"op":"impute","column":"x","method":"constant","value":"7,5"})).unwrap(), "x")[1], 7.5);
        let g = run(json!({"op":"impute","column":"g","method":"mode"})).unwrap();
        assert_eq!(to_strings(get(&g, "g").unwrap()).unwrap()[2].as_deref(), Some("a"));
    }

    #[test]
    fn math_cast_and_derive() {
        let z = nums(&run(json!({"op":"math","column":"x","function":"zscore","output":"z"})).unwrap(), "z");
        assert!((z[0] + 1.0 / 3f64.sqrt()).abs() < 1e-12 && z[1].is_nan());
        assert_eq!(nums(&run(json!({"op":"math","column":"x","function":"minmax"})).unwrap(), "x")[2], 1.0);
        assert_eq!(nums(&run(json!({"op":"cast","column":"t","to":"number"})).unwrap(), "t")[..2], [1234.5, 2.0]);
        let d = run(json!({"op":"cast","column":"f","to":"date"})).unwrap();
        let d = to_strings(get(&d, "f").unwrap()).unwrap();
        assert_eq!((d[0].as_deref(), d[1].as_deref(), d[2].as_deref()), (Some("2024-12-31"), Some("2024-01-15"), None));
        let e = run(json!({"op":"derive","name":"y","expression":"if(x > 2, x * 10, 0)"})).unwrap();
        assert_eq!(nums(&e, "y")[2], 40.0);
        assert!(run(json!({"op":"derive","name":"y","expression":"g + 1"})).is_err());
    }

    #[test]
    fn recipe_is_ordered_and_leaves_source_intact() {
        let df = frame();
        let steps = [
            step(json!({"op":"dedupe","columns":["g","x"]})),
            step(json!({"op":"sort","column":"x","descending":true})),
            step(json!({"op":"rename","from":"x","to":"valor"})),
            step(json!({"op":"drop","columns":["t","f"]})),
        ];
        let out = apply(&df, &steps).unwrap();
        assert_eq!((out.height(), out.width()), (3, 2));
        assert_eq!(nums(&out, "valor")[0], 4.0);
        assert_eq!(df.shape(), (4, 4));
        let e = apply(&df, &[steps[0].clone(), step(json!({"op":"math","column":"zz","function":"log"}))]).unwrap_err();
        assert!(e.to_string().contains("Paso 2"));
    }
}
