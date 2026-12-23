//! Canonical correlation between two sets of variables.

use super::factors::groups;
use super::{backward, complete, cross, eigen, forward, grid, root, sign, standardized};
use crate::analysis::check;
use faer::Mat;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::format::{num, p_value, pct};
use stataxis_core::{t, tf, AnalysisResult, BarSeries, Chart, ChartData, Metric, Module, NumberFormat as Nf, Result, ResultTable, StatError, Status, Table};
use stataxis_stats::dist::f_sf;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CanonicalParams {
    /// Primer conjunto de variables.
    pub x: Vec<String>,
    /// Segundo conjunto de variables.
    pub y: Vec<String>,
    #[serde(default)]
    pub group: Option<String>,
}

pub struct Pairs {
    pub correlations: Vec<f64>,
    /// Coefficients of the standardised variables: `x[pair][variable]`.
    pub x: Vec<Vec<f64>>,
    pub y: Vec<Vec<f64>>,
}

pub fn pairs(zx: &[Vec<f64>], zy: &[Vec<f64>]) -> Result<Pairs> {
    let (lx, ly) = (root(cross(zx, zx).as_ref())?, root(cross(zy, zy).as_ref())?);
    let half = forward(lx.as_ref(), cross(zx, zy).as_ref());
    // M = Lx^-1 Rxy Ly^-T, whose singular values are the correlations.
    let m = forward(ly.as_ref(), half.transpose().to_owned().as_ref()).transpose().to_owned();
    let (v, u) = eigen((&m * m.transpose()).as_ref())?;
    let k = zx.len().min(zy.len());
    let a = backward(lx.as_ref(), u.as_ref());
    let mut out = Pairs { correlations: vec![], x: vec![], y: vec![] };
    for (j, v) in v.iter().take(k).enumerate() {
        let r = v.max(0.0).sqrt();
        let s = sign((0..zx.len()).map(|i| a[(i, j)]));
        let w = Mat::from_fn(zy.len(), 1, |i, _| (0..zx.len()).map(|c| m[(c, i)] * u[(c, j)]).sum::<f64>() / r.max(1e-12));
        let b = backward(ly.as_ref(), w.as_ref());
        out.correlations.push(r.min(1.0));
        out.x.push((0..zx.len()).map(|i| s * a[(i, j)]).collect());
        out.y.push((0..zy.len()).map(|i| s * b[(i, 0)]).collect());
    }
    Ok(out)
}

/// Rao's F for the correlations from one onwards: Wilks, F, degrees and p.
pub fn wilks(r: &[f64], from: usize, n: f64, p: f64, q: f64) -> (f64, f64, f64, f64, f64) {
    let l: f64 = r[from..].iter().map(|r| 1.0 - r * r).product();
    let (p, q) = (p - from as f64, q - from as f64);
    let m = n - from as f64 - 1.0 - (p + q + 1.0) / 2.0;
    let d = p * p + q * q - 5.0;
    let s = if d > 0.0 { ((p * p * q * q - 4.0) / d).sqrt() } else { 1.0 };
    let df1 = p * q;
    let df2 = m * s - df1 / 2.0 + 1.0;
    let root = l.powf(1.0 / s);
    let f = (1.0 - root) / root * df2 / df1;
    (l, f, df1, df2, f_sf(f, df1, df2))
}

pub fn canonical_correlation(table: &Table, p: &CanonicalParams) -> Result<AnalysisResult> {
    if p.x.is_empty() || p.y.is_empty() {
        return Err(StatError::invalid(t!("Elige al menos una variable en cada conjunto.")));
    }
    if let Some(c) = p.x.iter().find(|c| p.y.contains(c)) {
        return Err(StatError::invalid(tf!("«{}» está en los dos conjuntos.", c)));
    }
    let all: Vec<String> = p.x.iter().chain(&p.y).cloned().collect();
    let (rows, v) = complete(table, &all, 2)?;
    let z = standardized(&v);
    let (zx, zy) = z.split_at(p.x.len());
    let c = pairs(zx, zy)?;
    let (n, k) = (rows.len(), c.correlations.len());
    let score = |z: &[Vec<f64>], w: &[f64]| (0..n).map(|i| z.iter().zip(w).map(|(z, w)| z[i] * w).sum()).collect::<Vec<f64>>();
    let ux: Vec<Vec<f64>> = c.x.iter().map(|w| score(zx, w)).collect();
    let uy: Vec<Vec<f64>> = c.y.iter().map(|w| score(zy, w)).collect();
    let load = |z: &[Vec<f64>], u: &[Vec<f64>]| cross(z, u);
    let (lx, ly) = (load(zx, &ux), load(zy, &uy));
    let mean_square = |l: &Mat<f64>, j: usize| (0..l.nrows()).map(|i| l[(i, j)].powi(2)).sum::<f64>() / l.nrows() as f64;

    let mut out = AnalysisResult::new(Module::Models, t!("Correlación canónica"));
    out.subtitle = format!("{} ↔ {}", p.x.join(", "), p.y.join(", "));
    let mut test = ResultTable::new("pairs", t!("Pares canónicos"), &[(t!("Par"), Nf::Integer), (t!("Correlación"), Nf::Auto), ("R²", Nf::Percent), (t!("Lambda de Wilks"), Nf::Auto), ("F", Nf::Auto), (t!("gl numerador"), Nf::Auto), (t!("gl denominador"), Nf::Auto), (t!("Valor p"), Nf::PValue)]);
    let mut useful = 0;
    let mut first = 1.0;
    for j in 0..k {
        let (l, f, d1, d2, q) = wilks(&c.correlations, j, n as f64, p.x.len() as f64, p.y.len() as f64);
        if j == useful && q < 0.05 {
            useful += 1;
        }
        if j == 0 {
            first = q;
        }
        test.push(vec![(j + 1).into(), c.correlations[j].into(), c.correlations[j].powi(2).into(), l.into(), f.into(), d1.into(), d2.into(), q.into()]);
    }
    let redundancy = |l: &Mat<f64>| (0..k).map(|j| mean_square(l, j) * c.correlations[j].powi(2)).sum::<f64>();
    let (rx, ry) = (redundancy(&lx), redundancy(&ly));
    out.metrics = vec![
        Metric::new("first", t!("Primera correlación"), c.correlations[0]),
        Metric::new("p", t!("Valor p"), first).format(Nf::PValue),
        Metric::new("useful", t!("Pares significativos"), useful).format(Nf::Integer),
        Metric::new("ry", t!("Del segundo conjunto explica el primero"), ry).format(Nf::Percent),
        Metric::new("rx", t!("Del primer conjunto explica el segundo"), rx).format(Nf::Percent),
        Metric::new("n", t!("Observaciones"), n).format(Nf::Integer),
    ];
    out.tables.push(test);
    let heads: Vec<String> = (1..=k).map(|j| tf!("Par {}", j)).collect();
    for (id, title, names, w, l) in [("x", t!("Primer conjunto"), &p.x, &c.x, &lx), ("y", t!("Segundo conjunto"), &p.y, &c.y, &ly)] {
        out.tables.push(grid(&format!("weights_{id}"), &tf!("{}: coeficientes tipificados", title), t!("Variable"), names, &heads, |i, j| w[j][i].into()));
        out.tables.push(grid(&format!("loadings_{id}"), &tf!("{}: correlación de cada variable con su eje", title), t!("Variable"), names, &heads, |i, j| l[(i, j)].into()));
    }
    let ratio = n as f64 / all.len() as f64;
    out.assumptions.push(check("sample_size", t!("Tamaño muestral"), if ratio >= 10.0 { Status::Ok } else { Status::Warn }, if ratio >= 10.0 { tf!("{} observaciones por variable.", num(ratio, 1)) } else { tf!("{} observaciones por variable: con menos de diez la correlación canónica sale inflada.", num(ratio, 1)) }));
    let widest = [zx, zy].iter().flat_map(|z| (0..z.len()).flat_map(move |i| (0..i).map(move |j| stataxis_stats::correlation::pearson(&z[i], &z[j]).abs()))).fold(0.0, f64::max);
    out.assumptions.push(check("collinearity", t!("Variables no redundantes"), if widest < 0.95 { Status::Ok } else { Status::Warn }, if widest < 0.95 { tf!("La mayor correlación dentro de un conjunto es {}.", num(widest, 2)) } else { tf!("Dentro de un conjunto hay una correlación de {}: los coeficientes son inestables, mira las correlaciones con el eje.", num(widest, 2)) }));

    out.interpretation.push(if first < 0.05 { tf!("Los dos conjuntos están relacionados ({}): su primera correlación canónica es {}.", p_value(first), num(c.correlations[0], 2)) } else { tf!("No hay pruebas de relación entre los dos conjuntos ({}).", p_value(first)) });
    if first < 0.05 {
        let top = |names: &[String], l: &Mat<f64>| {
            let mut o: Vec<usize> = (0..names.len()).collect();
            o.sort_by(|a, b| l[(*b, 0)].abs().total_cmp(&l[(*a, 0)].abs()));
            o.iter().take(3).map(|i| format!("{} ({})", names[*i], num(l[(*i, 0)], 2))).collect::<Vec<_>>().join(", ")
        };
        out.interpretation.push(tf!("El primer par une {} con {}.", top(&p.x, &lx), top(&p.y, &ly)));
        out.interpretation.push(tf!("El primer conjunto explica el {} de la varianza del segundo.", pct(ry, 1)));
    }
    let points = groups(table, p.group.as_ref(), &rows, &ux[0], &uy[0])?;
    out.charts.push(Chart::new("first", t!("Primer par canónico"), ChartData::Scatter { points, lines: vec![], bands: vec![], markers: vec![], vectors: vec![] }).labels(t!("Eje del primer conjunto"), t!("Eje del segundo conjunto")));
    for (id, title, names, l) in [("load_x", t!("Primer conjunto"), &p.x, &lx), ("load_y", t!("Segundo conjunto"), &p.y, &ly)] {
        let series = (0..useful.clamp(1, 2)).map(|j| BarSeries { name: heads[j].clone(), values: (0..names.len()).map(|i| l[(i, j)]).collect(), ..Default::default() }).collect();
        out.charts.push(Chart::new(id, &tf!("{}: correlación con su eje", title), ChartData::Bar { categories: names.clone(), series, horizontal: names.len() > 6, stacked: false, markers: vec![], lines: vec![] }).labels("", t!("Correlación")));
    }
    Ok(out)
}
