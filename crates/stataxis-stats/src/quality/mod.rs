//! Statistical quality control: control charts, capability, measurement
//! systems, acceptance sampling and reliability.

pub mod acceptance;
pub mod capability;
pub mod control;
pub mod gage;
pub mod life;
pub mod survival;

use crate::dist::{norm_cdf, norm_pdf};
use stataxis_core::{t, tf, Result, StatError, Table};
use statrs::function::gamma::ln_gamma;

/// Mean and standard deviation of the range of `n` standard normals.
pub fn range_constants(n: usize) -> (f64, f64) {
    const STEPS: usize = 320;
    const H: f64 = 0.05;
    let nf = n as f64;
    // Positions from -8 to 24 so that x + w is always on the grid.
    let cdf: Vec<f64> = (0..=2 * STEPS).map(|i| norm_cdf(-8.0 + H * i as f64)).collect();
    let density: Vec<f64> = (0..=STEPS).map(|i| norm_pdf(-8.0 + H * i as f64)).collect();
    let (mut first, mut second) = (0.0, 0.0);
    for j in 0..=STEPS {
        // P(R > w) with w = j H, then Simpson over w.
        let below: f64 = nf * H * (0..=STEPS).map(|i| density[i] * (cdf[i + j] - cdf[i]).powi(n as i32 - 1)).sum::<f64>();
        let weight = H / 3.0 * if j == 0 || j == STEPS { 1.0 } else if j % 2 == 1 { 4.0 } else { 2.0 };
        first += weight * (1.0 - below);
        second += weight * 2.0 * H * j as f64 * (1.0 - below);
    }
    (first, (second - first * first).max(0.0).sqrt())
}

/// Expected standard deviation of `n` standard normals.
pub fn c4(n: f64) -> f64 {
    (2.0 / (n - 1.0)).sqrt() * (ln_gamma(n / 2.0) - ln_gamma((n - 1.0) / 2.0)).exp()
}

pub(crate) struct Subgroup {
    pub label: String,
    pub values: Vec<f64>,
}

/// Subgroups made of the columns of each row, of the rows that share a value
/// of `group` or, without it, of every `size` consecutive rows.
pub(crate) fn subgroups(table: &Table, columns: &[String], group: Option<&String>, size: usize) -> Result<Vec<Subgroup>> {
    let first = columns.first().ok_or_else(|| StatError::invalid(t!("Elige al menos una columna de medidas.")))?;
    if columns.len() > 1 {
        let cols = columns.iter().map(|c| table.numeric(c)).collect::<Result<Vec<_>>>()?;
        return Ok((0..table.n_rows())
            .map(|i| Subgroup { label: table.row_number(i).to_string(), values: cols.iter().map(|c| c[i]).filter(|v| v.is_finite()).collect() })
            .filter(|s| !s.values.is_empty())
            .collect());
    }
    let v = table.numeric(first)?;
    if let Some(g) = group.filter(|g| !g.is_empty()) {
        // In order of appearance, which is the order of time.
        let f = table.factor(g)?;
        let mut place: Vec<Option<usize>> = vec![None; f.levels.len()];
        let mut out: Vec<Subgroup> = Vec::new();
        for (c, x) in f.codes.iter().zip(v) {
            if let (Some(c), true) = (c, x.is_finite()) {
                let at = *place[*c].get_or_insert_with(|| {
                    out.push(Subgroup { label: f.levels[*c].clone(), values: vec![] });
                    out.len() - 1
                });
                out[at].values.push(*x);
            }
        }
        return Ok(out);
    }
    if !(1..=1000).contains(&size) {
        return Err(StatError::invalid(t!("El tamaño del subgrupo debe estar entre 1 y 1000.")));
    }
    let all: Vec<(usize, f64)> = v.iter().enumerate().filter(|v| v.1.is_finite()).map(|(i, v)| (i, *v)).collect();
    Ok(all.chunks(size).enumerate().map(|(k, c)| Subgroup { label: if size == 1 { table.row_number(c[0].0).to_string() } else { (k + 1).to_string() }, values: c.iter().map(|v| v.1).collect() }).collect())
}

/// Ways of estimating the short-term deviation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Within {
    #[default]
    Pooled,
    /// Media de los recorridos.
    Range,
    /// Media de las desviaciones típicas.
    Std,
    /// Recorrido móvil de dos valores consecutivos, para datos individuales.
    MovingRange,
}

/// Short-term deviation and its degrees of freedom.
pub(crate) fn within(groups: &[Subgroup], method: Within) -> Result<(f64, f64)> {
    let single = groups.iter().all(|g| g.values.len() == 1);
    let least = || StatError::invalid(t!("Hacen falta al menos dos subgrupos con dos medidas cada uno, o datos individuales con el recorrido móvil."));
    if single || method == Within::MovingRange {
        let v: Vec<f64> = groups.iter().flat_map(|g| g.values.iter().copied()).collect();
        if v.len() < 3 {
            return Err(least());
        }
        let mr = v.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f64>() / (v.len() - 1) as f64;
        // Usual approximation for overlapping ranges.
        return positive(mr / range_constants(2).0, 0.62 * (v.len() - 1) as f64);
    }
    let useful: Vec<&Vec<f64>> = groups.iter().map(|g| &g.values).filter(|v| v.len() > 1).collect();
    if useful.is_empty() {
        return Err(least());
    }
    let df: f64 = useful.iter().map(|v| v.len() as f64 - 1.0).sum();
    if method == Within::Pooled {
        let ss: f64 = useful.iter().map(|v| crate::descriptive::variance(v) * (v.len() as f64 - 1.0)).sum();
        return positive((ss / df).sqrt(), df);
    }
    if method == Within::Range && useful.iter().any(|v| v.len() > 50) {
        return Err(StatError::invalid(t!("El recorrido no sirve con subgrupos de más de 50 medidas: usa la desviación típica.")));
    }
    let mut known: std::collections::BTreeMap<usize, (f64, f64)> = std::collections::BTreeMap::new();
    let (mut sum, mut weights) = (0.0, 0.0);
    for v in &useful {
        // Weighted by the precision of each estimate, so that sizes may differ.
        let (center, spread) = *known.entry(v.len()).or_insert_with(|| if method == Within::Range { range_constants(v.len()) } else { let c = c4(v.len() as f64); (c, (1.0 - c * c).sqrt()) });
        let x = if method == Within::Range { spread_of(v) } else { crate::descriptive::std_dev(v) };
        let w = (center / spread).powi(2);
        sum += w * x / center;
        weights += w;
    }
    positive(sum / weights, if method == Within::Range { 0.9 * df } else { df })
}

pub(crate) fn spread_of(v: &[f64]) -> f64 {
    let (lo, hi) = v.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(*x), b.max(*x)));
    hi - lo
}

fn positive(s: f64, df: f64) -> Result<(f64, f64)> {
    if s > 0.0 && s.is_finite() {
        Ok((s, df))
    } else {
        Err(StatError::invalid(t!("Las medidas no varían dentro de los subgrupos.")))
    }
}

pub(crate) fn unknown(name: &str) -> StatError {
    StatError::invalid(tf!("Falta «{}» en la configuración.", name))
}
