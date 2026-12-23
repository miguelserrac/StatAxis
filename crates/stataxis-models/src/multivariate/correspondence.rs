//! Simple and multiple correspondence analysis.

use super::{eigen, grid, percent, sign};
use crate::analysis::check;
use faer::Mat;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::format::{num, p_value, pct};
use stataxis_core::{t, tf, AnalysisResult, BarSeries, Chart, ChartData, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, StatError, Status, Table};
use stataxis_stats::contingency::chi_square;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CorrespondenceParams {
    /// Dos columnas de categorías, o más para el análisis múltiple.
    pub columns: Vec<String>,
    /// Columna con el número de casos de cada fila, si la tabla ya está agrupada.
    #[serde(default)]
    pub count: Option<String>,
}

/// Principal coordinates of the rows and columns of a table of counts.
#[derive(Debug, Clone)]
pub struct Map {
    pub inertia: Vec<f64>,
    pub total: f64,
    pub masses: [Vec<f64>; 2],
    /// `coordinates[side][axis][category]`.
    pub coordinates: [Vec<Vec<f64>>; 2],
}

impl Map {
    /// Part of the inertia of an axis due to a category.
    pub fn contribution(&self, side: usize, axis: usize, i: usize) -> f64 {
        self.masses[side][i] * self.coordinates[side][axis][i].powi(2) / self.inertia[axis]
    }
    /// How well an axis shows a category; all the axes add up to one.
    pub fn quality(&self, side: usize, axis: usize, i: usize) -> f64 {
        let c = &self.coordinates[side];
        c[axis][i].powi(2) / c.iter().map(|a| a[i].powi(2)).sum::<f64>().max(1e-300)
    }
}

pub fn correspondence_map(counts: &[Vec<f64>]) -> Result<Map> {
    let n: f64 = counts.iter().flatten().sum();
    let r: Vec<f64> = counts.iter().map(|c| c.iter().sum::<f64>() / n).collect();
    let c: Vec<f64> = (0..counts[0].len()).map(|j| counts.iter().map(|r| r[j]).sum::<f64>() / n).collect();
    let s = |i: usize, j: usize| (counts[i][j] / n - r[i] * c[j]) / (r[i] * c[j]).sqrt();
    let (a, b) = (r.len(), c.len());
    // The smaller side gives the axes; the other follows from them.
    let wide = b > a;
    let (p, q) = if wide { (a, b) } else { (b, a) };
    let at = |i: usize, j: usize| if wide { s(j, i) } else { s(i, j) };
    let m = Mat::from_fn(p, p, |x, y| (0..q).map(|i| at(i, x) * at(i, y)).sum::<f64>());
    let (v, u) = eigen(m.as_ref())?;
    let total: f64 = v.iter().map(|v| v.max(0.0)).sum();
    let k = v.iter().take(a.min(b) - 1).take_while(|v| **v > 1e-12 * total.max(1e-300)).count();
    let (near, far) = if wide { (&r, &c) } else { (&c, &r) };
    let mut small = vec![];
    let mut large = vec![];
    for j in 0..k {
        let s = sign((0..p).map(|i| u[(i, j)]));
        let d = v[j].sqrt();
        small.push((0..p).map(|i| s * u[(i, j)] * d / near[i].sqrt()).collect::<Vec<f64>>());
        large.push((0..q).map(|i| s * (0..p).map(|x| at(i, x) * u[(x, j)]).sum::<f64>() / far[i].sqrt()).collect::<Vec<f64>>());
    }
    let coordinates = if wide { [small, large] } else { [large, small] };
    Ok(Map { inertia: v[..k].to_vec(), total, masses: [r, c], coordinates })
}

fn weights(table: &Table, count: Option<&String>) -> Result<Vec<f64>> {
    let Some(c) = count else { return Ok(vec![1.0; table.n_rows()]) };
    let v = table.numeric(c)?.to_vec();
    if v.iter().any(|v| *v < 0.0) {
        return Err(StatError::invalid(tf!("«{}» tiene recuentos negativos.", c)));
    }
    Ok(v.into_iter().map(|v| if v.is_finite() { v } else { 0.0 }).collect())
}

pub fn correspondence(table: &Table, p: &CorrespondenceParams) -> Result<AnalysisResult> {
    if p.columns.len() < 2 {
        return Err(StatError::invalid(t!("Elige al menos dos columnas de categorías.")));
    }
    if (1..p.columns.len()).any(|i| p.columns[..i].contains(&p.columns[i])) {
        return Err(StatError::invalid(t!("Hay una variable repetida.")));
    }
    let w = weights(table, p.count.as_ref())?;
    let f = p.columns.iter().map(|c| table.factor(c)).collect::<Result<Vec<_>>>()?;
    for (f, name) in f.iter().zip(&p.columns) {
        if !(2..=60).contains(&f.levels.len()) {
            return Err(StatError::invalid(tf!("«{}» debe tener entre 2 y 60 categorías.", name)));
        }
    }
    let rows: Vec<usize> = (0..table.n_rows()).filter(|i| w[*i] > 0.0 && f.iter().all(|f| f.codes[*i].is_some())).collect();
    let n: f64 = rows.iter().map(|i| w[*i]).sum();
    if rows.is_empty() {
        return Err(StatError::insufficient(t!("el análisis de correspondencias"), 2, 0));
    }
    // Levels that no complete row uses are left out.
    let used: Vec<Vec<usize>> = f.iter().map(|f| (0..f.levels.len()).filter(|k| rows.iter().any(|i| f.codes[*i] == Some(*k))).collect()).collect();
    if used.iter().any(|u| u.len() < 2) {
        return Err(StatError::invalid(t!("Alguna columna tiene una sola categoría en las filas usadas.")));
    }
    let place = |v: usize, i: usize| used[v].iter().position(|k| Some(*k) == f[v].codes[i]).unwrap_or(0);
    let names: Vec<Vec<String>> = f.iter().zip(&used).map(|(f, u)| u.iter().map(|k| f.levels[*k].clone()).collect()).collect();
    let mut out = AnalysisResult::new(Module::Models, tf!("Correspondencias · {}", p.columns.join(", ")));

    if p.columns.len() == 2 {
        let mut counts = vec![vec![0.0; names[1].len()]; names[0].len()];
        for i in &rows {
            counts[place(0, *i)][place(1, *i)] += w[*i];
        }
        let m = correspondence_map(&counts)?;
        let chi = chi_square(&counts)?;
        out.subtitle = t!("Simple").into();
        if m.inertia.is_empty() {
            return Err(StatError::invalid(t!("Las dos columnas son exactamente independientes: no hay asociación que representar.")));
        }
        let k = m.inertia.len();
        let two = m.inertia.iter().take(2).sum::<f64>() / m.total;
        out.metrics = vec![
            Metric::new("inertia", t!("Inercia total"), m.total),
            Metric::new("two", t!("Recogida en el mapa"), two).format(Nf::Percent),
            Metric::new("chi2", "χ²", chi.statistic),
            Metric::new("p", t!("Valor p"), chi.p_value).format(Nf::PValue),
            Metric::new("cramer", t!("V de Cramér"), chi.cramers_v),
            Metric::new("n", t!("Casos"), n),
        ];
        out.tables.push(axes(&m.inertia, m.total));
        for (side, id) in ["rows", "columns"].into_iter().enumerate() {
            let shown = k.min(3);
            let mut heads = vec![t!("Peso").to_string()];
            heads.extend((1..=shown).map(|a| tf!("Eje {}", a)));
            heads.extend((1..=shown.min(2)).map(|a| tf!("Contribución al eje {}", a)));
            heads.push(t!("Calidad en el mapa").into());
            let table = grid(id, &tf!("Categorías de {}", p.columns[side]), &p.columns[side], &names[side], &heads, |i, h| match h {
                0 => m.masses[side][i].into(),
                h if h <= shown => m.coordinates[side][h - 1][i].into(),
                h if h <= shown + shown.min(2) => m.contribution(side, h - shown - 1, i).into(),
                _ => (0..k.min(2)).map(|a| m.quality(side, a, i)).sum::<f64>().into(),
            });
            let shares: Vec<usize> = std::iter::once(1).chain(shown + 2..=heads.len()).collect();
            out.tables.push(percent(table, &shares));
        }
        out.assumptions.push(check("association", t!("Asociación entre las columnas"), if chi.p_value < 0.05 { Status::Ok } else { Status::Violated }, if chi.p_value < 0.05 { tf!("Hay asociación ({}): el mapa la describe.", p_value(chi.p_value)) } else { tf!("No se detecta asociación ({}): las distancias del mapa pueden ser azar.", p_value(chi.p_value)) }));
        out.assumptions.push(check("map", t!("Calidad del mapa"), if two >= 0.7 { Status::Ok } else { Status::Warn }, tf!("Los dos primeros ejes recogen el {} de la inercia.", pct(two, 1))));
        out.interpretation.push(if chi.p_value < 0.05 { tf!("{} y {} están asociadas ({}, V de Cramér = {}).", p.columns[0], p.columns[1], p_value(chi.p_value), num(chi.cramers_v, 2)) } else { tf!("No hay pruebas de asociación entre {} y {} ({}).", p.columns[0], p.columns[1], p_value(chi.p_value)) });
        // Pairs that appear together most above what independence predicts.
        let mut pairs: Vec<(f64, usize, usize)> = chi.residuals.iter().enumerate().flat_map(|(i, r)| r.iter().enumerate().map(move |(j, v)| (*v, i, j))).filter(|v| v.0 > 1.96).collect();
        pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
        if !pairs.is_empty() && chi.p_value < 0.05 {
            out.interpretation.push(tf!("Se dan juntas más de lo esperado: {}.", pairs.iter().take(4).map(|v| format!("{} – {}", names[0][v.1], names[1][v.2])).collect::<Vec<_>>().join("; ")));
        }
        let second = |s: usize, i: usize| if k > 1 { m.coordinates[s][1][i] } else { 0.0 };
        let points = (0..2)
            .map(|s| {
                PointSet::new(&p.columns[s], &m.coordinates[s][0], &(0..names[s].len()).map(|i| second(s, i)).collect::<Vec<f64>>()).named(names[s].clone())
            })
            .collect();
        out.charts.push(map(points, &m.inertia, m.total));
        out.charts.push(inertia_chart(&m.inertia, m.total));
        let reach = chi.residuals.iter().flatten().fold(2.0f64, |m, v| m.max(v.abs()));
        out.charts.push(Chart::new("residuals", t!("Casillas por encima o por debajo de lo esperado (residuos)"), ChartData::Heatmap { x: names[1].clone(), y: names[0].clone(), values: chi.residuals.clone(), min: -reach, max: reach }).labels(&p.columns[1], &p.columns[0]));
        return Ok(out);
    }

    // Multiple: the indicator table through its product by categories.
    let q = p.columns.len() as f64;
    let start: Vec<usize> = names.iter().scan(0, |a, n| { let s = *a; *a += n.len(); Some(s) }).collect();
    let size: usize = names.iter().map(Vec::len).sum();
    let mut burt = Mat::<f64>::zeros(size, size);
    for i in &rows {
        let at: Vec<usize> = (0..p.columns.len()).map(|v| start[v] + place(v, *i)).collect();
        for a in &at {
            for b in &at {
                burt[(*a, *b)] += w[*i];
            }
        }
    }
    let mass: Vec<f64> = (0..size).map(|j| burt[(j, j)] / (n * q)).collect();
    let s = Mat::from_fn(size, size, |a, b| burt[(a, b)] / (n * q * q) / (mass[a] * mass[b]).sqrt() - (mass[a] * mass[b]).sqrt());
    let (v, u) = eigen(s.as_ref())?;
    // Benzécri's correction removes the inertia that the coding itself adds.
    let mut real: Vec<f64> = v.iter().take(size - names.len()).take_while(|v| **v > 1.0 / q + 1e-12).copied().collect();
    if real.is_empty() {
        return Err(StatError::invalid(t!("Las columnas son independientes: no hay asociación que representar.")));
    }
    real.truncate(10);
    let adjusted: Vec<f64> = real.iter().map(|v| (q / (q - 1.0) * (v - 1.0 / q)).powi(2)).collect();
    let all: f64 = v.iter().filter(|v| **v > 1.0 / q).map(|v| (q / (q - 1.0) * (v - 1.0 / q)).powi(2)).sum();
    let k = real.len();
    let coord: Vec<Vec<f64>> = (0..k).map(|j| { let s = sign((0..size).map(|i| u[(i, j)])); (0..size).map(|i| s * u[(i, j)] * v[j].sqrt() / mass[i].sqrt()).collect() }).collect();
    let two = adjusted.iter().take(2).sum::<f64>() / all;
    out.subtitle = t!("Múltiple").into();
    out.metrics = vec![
        Metric::new("two", t!("Recogida en el mapa"), two).format(Nf::Percent),
        Metric::new("variables", t!("Variables"), p.columns.len()).format(Nf::Integer),
        Metric::new("categories", t!("Categorías"), size).format(Nf::Integer),
        Metric::new("n", t!("Casos"), n),
    ];
    let mut ax = ResultTable::new("axes", t!("Ejes"), &[(t!("Eje"), Nf::Auto), (t!("Autovalor"), Nf::Auto), (t!("Inercia corregida"), Nf::Auto), (t!("Proporción"), Nf::Percent), (t!("Acumulada"), Nf::Percent)]);
    let mut sum = 0.0;
    for j in 0..k {
        sum += adjusted[j] / all;
        ax.push(vec![(j + 1).to_string().as_str().into(), real[j].into(), adjusted[j].into(), (adjusted[j] / all).into(), sum.into()]);
    }
    out.tables.push(ax);
    let shown = k.min(3);
    let mut heads = vec![(t!("Variable"), Nf::Auto), (t!("Categoría"), Nf::Auto), (t!("Peso"), Nf::Percent)];
    let axis: Vec<String> = (1..=shown).map(|a| tf!("Eje {}", a)).collect();
    let part: Vec<String> = (1..=shown.min(2)).map(|a| tf!("Contribución al eje {}", a)).collect();
    heads.extend(axis.iter().map(|a| (a.as_str(), Nf::Auto)));
    heads.extend(part.iter().map(|a| (a.as_str(), Nf::Percent)));
    let mut cat = ResultTable::new("categories", t!("Categorías"), &heads);
    for (vi, list) in names.iter().enumerate() {
        for (c, name) in list.iter().enumerate() {
            let i = start[vi] + c;
            let mut row = vec![p.columns[vi].as_str().into(), name.as_str().into(), mass[i].into()];
            row.extend((0..shown).map(|a| coord[a][i].into()));
            row.extend((0..shown.min(2)).map(|a| (mass[i] * coord[a][i].powi(2) / real[a]).into()));
            cat.push(row);
        }
    }
    out.tables.push(cat);
    // Share of each axis that comes from each variable.
    let eta = |vi: usize, a: usize| (0..names[vi].len()).map(|c| { let i = start[vi] + c; mass[i] * q * coord[a][i].powi(2) }).sum::<f64>();
    let mut disc = ResultTable::new("variables", t!("Relación de cada variable con los ejes (η²)"), &{ let mut h = vec![(t!("Variable"), Nf::Auto)]; h.extend(axis.iter().map(|a| (a.as_str(), Nf::Auto))); h });
    for (vi, name) in p.columns.iter().enumerate() {
        let mut row = vec![name.as_str().into()];
        row.extend((0..shown).map(|a| eta(vi, a).into()));
        disc.push(row);
    }
    out.tables.push(disc);
    out.assumptions.push(check("map", t!("Calidad del mapa"), if two >= 0.7 { Status::Ok } else { Status::Warn }, tf!("Los dos primeros ejes recogen el {} de la inercia.", pct(two, 1))));
    let rare: Vec<String> = names.iter().enumerate().flat_map(|(vi, l)| l.iter().enumerate().filter(|(c, _)| mass[start[vi] + c] * q < 0.05).map(|(_, n)| n.clone()).collect::<Vec<_>>()).collect();
    out.assumptions.push(if rare.is_empty() { check("rare", t!("Categorías frecuentes"), Status::Ok, t!("Todas las categorías tienen al menos el 5 % de los casos.")) } else { check("rare", t!("Categorías frecuentes"), Status::Warn, tf!("Tienen menos del 5 % de los casos y pueden dominar un eje: {}.", rare.join(", "))) });
    for a in 0..k.min(2) {
        let mut o: Vec<usize> = (0..size).collect();
        o.sort_by(|x, y| (mass[*y] * coord[a][*y].powi(2)).total_cmp(&(mass[*x] * coord[a][*x].powi(2))));
        let name = |i: usize| names.iter().zip(&start).find(|(l, s)| i >= **s && i < **s + l.len()).map(|(l, s)| l[i - s].clone()).unwrap_or_default();
        let side = |up: bool| o.iter().take(6).filter(|i| (coord[a][**i] > 0.0) == up).map(|i| name(*i)).collect::<Vec<_>>().join(", ");
        let (high, low) = (side(true), side(false));
        out.interpretation.push(if high.is_empty() || low.is_empty() { tf!("El eje {} ({}) separa del resto: {}.", a + 1, pct(adjusted[a] / all, 1), format!("{high}{low}")) } else { tf!("El eje {} ({}) opone {} a {}.", a + 1, pct(adjusted[a] / all, 1), high, low) });
    }
    let points = names
        .iter()
        .enumerate()
        .map(|(vi, l)| {
            let r = start[vi]..start[vi] + l.len();
            PointSet::new(&p.columns[vi], &coord[0][r.clone()], &if k > 1 { coord[1][r].to_vec() } else { vec![0.0; l.len()] }).named(l.clone())
        })
        .collect();
    out.charts.push(map(points, &adjusted, all));
    out.charts.push(inertia_chart(&adjusted, all));
    Ok(out)
}

fn axes(inertia: &[f64], total: f64) -> ResultTable {
    let mut out = ResultTable::new("axes", t!("Ejes"), &[(t!("Eje"), Nf::Auto), (t!("Valor singular"), Nf::Auto), (t!("Inercia"), Nf::Auto), (t!("Proporción"), Nf::Percent), (t!("Acumulada"), Nf::Percent)]);
    let mut sum = 0.0;
    for (j, v) in inertia.iter().enumerate() {
        sum += v / total;
        out.push(vec![(j + 1).to_string().as_str().into(), v.sqrt().into(), (*v).into(), (v / total).into(), sum.into()]);
    }
    out
}

fn map(points: Vec<PointSet>, inertia: &[f64], total: f64) -> Chart {
    let label = |a: usize| inertia.get(a).map_or_else(String::new, |v| tf!("Eje {} ({})", a + 1, pct(v / total, 1)));
    Chart::new("map", t!("Mapa de categorías"), ChartData::Scatter { points, lines: vec![], bands: vec![], markers: vec![stataxis_core::Marker::x(0.0, ""), stataxis_core::Marker::y(0.0, "")], vectors: vec![] }).labels(&label(0), &label(1))
}

fn inertia_chart(inertia: &[f64], total: f64) -> Chart {
    let shown = inertia.len().min(15);
    Chart::new("inertia", t!("Inercia de cada eje"), ChartData::Bar { categories: (1..=shown).map(|i| i.to_string()).collect(), series: vec![BarSeries { name: t!("% de la inercia").into(), values: inertia[..shown].iter().map(|v| 100.0 * v / total).collect(), ..Default::default() }], horizontal: false, stacked: false, markers: vec![], lines: vec![] }).labels(t!("Eje"), t!("% de la inercia"))
}
