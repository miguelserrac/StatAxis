//! Discriminant analysis: the directions that separate known groups and the
//! rule that assigns a new row to one of them.

use super::factors::oriented;
use super::{backward, complete, eigen, forward, grid, log_det, percent, root};
use crate::analysis::{action, check};
use faer::Mat;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{num, p_value, pct};
use stataxis_core::{t, tf, AnalysisResult, BarSeries, Chart, ChartData, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, Section, StatError, Status, Table};
use stataxis_stats::dist::chi2_sf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Priors {
    /// Según el tamaño de cada grupo.
    #[default]
    Proportional,
    Equal,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DiscriminantParams {
    pub columns: Vec<String>,
    /// Columna con el grupo de cada fila; las filas sin grupo se clasifican.
    pub group: String,
    #[serde(default)]
    pub priors: Priors,
    /// Una matriz de covarianzas para cada grupo en lugar de una común.
    #[serde(default)]
    pub quadratic: bool,
}

/// Classification rule: means, inverse roots of the covariances and priors.
pub struct Rule {
    means: Vec<Vec<f64>>,
    roots: Vec<Mat<f64>>,
    priors: Vec<f64>,
}

type Row<'a> = &'a dyn Fn(usize, usize) -> f64;

/// Means, covariances of each group and their sizes.
fn moments(x: Row, p: usize, codes: &[usize], keep: &dyn Fn(usize) -> bool, g: usize) -> (Vec<Vec<f64>>, Vec<Mat<f64>>, Vec<f64>) {
    let mut n = vec![0.0; g];
    let mut m = vec![vec![0.0; p]; g];
    for (i, c) in codes.iter().enumerate().filter(|(i, _)| keep(*i)) {
        n[*c] += 1.0;
        (0..p).for_each(|j| m[*c][j] += x(i, j));
    }
    m.iter_mut().zip(&n).for_each(|(m, n)| m.iter_mut().for_each(|v| *v /= n));
    let mut s = vec![Mat::<f64>::zeros(p, p); g];
    for (i, c) in codes.iter().enumerate().filter(|(i, _)| keep(*i)) {
        let d: Vec<f64> = (0..p).map(|j| x(i, j) - m[*c][j]).collect();
        for a in 0..p {
            for b in 0..=a {
                s[*c][(a, b)] += d[a] * d[b];
            }
        }
    }
    let s = s.iter().zip(&n).map(|(s, n)| Mat::from_fn(p, p, |a, b| s[(a.max(b), a.min(b))] / (n - 1.0))).collect();
    (m, s, n)
}

fn pooled(s: &[Mat<f64>], n: &[f64]) -> Mat<f64> {
    let (total, g) = (n.iter().sum::<f64>(), n.len() as f64);
    Mat::from_fn(s[0].nrows(), s[0].nrows(), |a, b| s.iter().zip(n).map(|(s, n)| s[(a, b)] * (n - 1.0)).sum::<f64>() / (total - g))
}

impl Rule {
    pub fn fit(x: Row, p: usize, codes: &[usize], keep: &dyn Fn(usize) -> bool, g: usize, quadratic: bool, priors: Priors) -> Result<Self> {
        let (means, s, n) = moments(x, p, codes, keep, g);
        let roots = if quadratic { s.iter().map(|s| root(s.as_ref())).collect::<Result<_>>()? } else { vec![root(pooled(&s, &n).as_ref())?] };
        let total: f64 = n.iter().sum();
        Ok(Self { means, roots, priors: n.iter().map(|n| if priors == Priors::Equal { 1.0 / g as f64 } else { n / total }).collect() })
    }

    /// Probability of each group.
    pub fn posterior(&self, row: &[f64]) -> Vec<f64> {
        let score: Vec<f64> = (0..self.means.len())
            .map(|g| {
                let l = &self.roots[g.min(self.roots.len() - 1)];
                let d = Mat::from_fn(row.len(), 1, |i, _| row[i] - self.means[g][i]);
                let z = forward(l.as_ref(), d.as_ref());
                self.priors[g].ln() - 0.5 * log_det(l.as_ref()) - 0.5 * (0..row.len()).map(|i| z[(i, 0)].powi(2)).sum::<f64>()
            })
            .collect();
        let top = score.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let e: Vec<f64> = score.iter().map(|s| (s - top).exp()).collect();
        let sum: f64 = e.iter().sum();
        e.iter().map(|e| e / sum).collect()
    }
}

fn best(p: &[f64]) -> usize {
    (0..p.len()).fold(0, |a, b| if p[b] > p[a] { b } else { a })
}

/// Eigenvalues of between over within and the canonical coefficients.
pub fn canonical(x: Row, p: usize, codes: &[usize], g: usize) -> Result<(Vec<f64>, Vec<Vec<f64>>, Mat<f64>)> {
    let (m, s, n) = moments(x, p, codes, &|_| true, g);
    let w = pooled(&s, &n);
    let total: f64 = n.iter().sum();
    let grand: Vec<f64> = (0..p).map(|j| m.iter().zip(&n).map(|(m, n)| m[j] * n).sum::<f64>() / total).collect();
    let b = Mat::from_fn(p, p, |a, c| m.iter().zip(&n).map(|(m, n)| n * (m[a] - grand[a]) * (m[c] - grand[c])).sum::<f64>() / (total - g as f64));
    let l = root(w.as_ref())?;
    let half = forward(l.as_ref(), b.as_ref());
    let c = forward(l.as_ref(), half.transpose().to_owned().as_ref());
    let c = Mat::from_fn(p, p, |i, j| (c[(i, j)] + c[(j, i)]) / 2.0);
    let (v, u) = eigen(c.as_ref())?;
    let k = p.min(g - 1);
    let a = backward(l.as_ref(), u.as_ref());
    Ok((v[..k].iter().map(|v| v.max(0.0)).collect(), (0..k).map(|j| oriented(&a, j)).collect(), w))
}

/// Box's test of equal covariances, with the chi-square approximation.
pub fn box_m(x: Row, p: usize, codes: &[usize], g: usize) -> Option<(f64, f64, f64)> {
    let (_, s, n) = moments(x, p, codes, &|_| true, g);
    if n.iter().any(|n| *n <= p as f64 + 1.0) {
        return None;
    }
    let (total, pf, gf) = (n.iter().sum::<f64>() - g as f64, p as f64, g as f64);
    let l = root(pooled(&s, &n).as_ref()).ok()?;
    let each = s.iter().map(|s| root(s.as_ref()).ok().map(|l| log_det(l.as_ref()))).collect::<Option<Vec<f64>>>()?;
    let m = total * log_det(l.as_ref()) - each.iter().zip(&n).map(|(d, n)| (n - 1.0) * d).sum::<f64>();
    let c = (n.iter().map(|n| 1.0 / (n - 1.0)).sum::<f64>() - 1.0 / total) * (2.0 * pf * pf + 3.0 * pf - 1.0) / (6.0 * (pf + 1.0) * (gf - 1.0));
    let df = pf * (pf + 1.0) * (gf - 1.0) / 2.0;
    Some((m, (1.0 - c) * m, chi2_sf((1.0 - c) * m, df)))
}

/// Group predicted for each row by a rule that has not seen it: one by one,
/// or in ten parts when there are many rows.
pub fn validated(x: Row, p: usize, codes: &[usize], g: usize, quadratic: bool, priors: Priors) -> Option<Vec<usize>> {
    let n = codes.len();
    let parts = if n <= 600 { n } else { 10 };
    let mut out = vec![0; n];
    for part in 0..parts {
        let rule = Rule::fit(x, p, codes, &|i| i % parts != part, g, quadratic, priors).ok()?;
        for i in (part..n).step_by(parts) {
            out[i] = best(&rule.posterior(&(0..p).map(|j| x(i, j)).collect::<Vec<f64>>()));
        }
    }
    Some(out)
}

pub fn discriminant(table: &Table, q: &DiscriminantParams) -> Result<AnalysisResult> {
    if q.columns.contains(&q.group) {
        return Err(StatError::invalid(t!("La columna de los grupos no puede ser también una variable.")));
    }
    let (rows, x) = complete(table, &q.columns, 1)?;
    let f = table.factor(&q.group)?;
    let (g, p) = (f.levels.len(), q.columns.len());
    if !(2..=20).contains(&g) {
        return Err(StatError::invalid(tf!("«{}» debe tener entre 2 y 20 grupos.", q.group)));
    }
    let known: Vec<usize> = (0..rows.len()).filter(|i| f.codes[rows[*i]].is_some()).collect();
    let codes: Vec<usize> = known.iter().filter_map(|i| f.codes[rows[*i]]).collect();
    let n = codes.len();
    let size = |k: usize| codes.iter().filter(|c| **c == k).count();
    if let Some(k) = (0..g).find(|k| size(*k) < if q.quadratic { p + 2 } else { 2 }) {
        return Err(StatError::invalid(tf!("El grupo «{}» tiene pocas filas completas para estas variables.", f.levels[k])));
    }
    if n < g + p + 2 {
        return Err(StatError::insufficient(t!("el análisis discriminante"), g + p + 2, n));
    }
    let at = |i: usize, j: usize| x[j][known[i]];
    let (values, coef, w) = canonical(&at, p, &codes, g)?;
    let rule = Rule::fit(&at, p, &codes, &|_| true, g, q.quadratic, q.priors)?;
    let post: Vec<Vec<f64>> = (0..n).map(|i| rule.posterior(&(0..p).map(|j| at(i, j)).collect::<Vec<f64>>())).collect();
    let own: Vec<usize> = post.iter().map(|p| best(p)).collect();
    let fresh = validated(&at, p, &codes, g, q.quadratic, q.priors);
    let hits = |v: &[usize]| v.iter().zip(&codes).filter(|(a, b)| a == b).count() as f64 / n as f64;
    let k = values.len();
    let names: Vec<String> = (1..=k).map(|j| tf!("Función {}", j)).collect();

    let mut out = AnalysisResult::new(Module::Models, tf!("Análisis discriminante · {}", q.group));
    out.subtitle = if q.quadratic { t!("Cuadrático").into() } else { t!("Lineal").into() };
    out.metrics.push(Metric::new("own", t!("Acierto con los propios datos"), hits(&own)).format(Nf::Percent));
    if let Some(v) = &fresh {
        out.metrics.push(Metric::new("fresh", t!("Acierto en validación"), hits(v)).format(Nf::Percent));
    }
    // What a rule that ignores the variables would get right.
    let blind = (0..g).map(size).max().unwrap_or(0) as f64 / n as f64;
    out.metrics.push(Metric::new("blind", t!("Acierto sin variables"), blind).format(Nf::Percent));

    let mut e = ResultTable::new("functions", t!("Funciones discriminantes"), &[(t!("Función"), Nf::Auto), (t!("Autovalor"), Nf::Auto), (t!("Separación que recoge"), Nf::Percent), (t!("Correlación canónica"), Nf::Auto), (t!("Lambda de Wilks"), Nf::Auto), ("χ²", Nf::Auto), (t!("gl"), Nf::Integer), (t!("Valor p"), Nf::PValue)]);
    let total: f64 = values.iter().sum();
    let mut first = 1.0;
    for j in 0..k {
        let rest: f64 = values[j..].iter().map(|v| (1.0 + v).ln()).sum();
        let stat = (n as f64 - 1.0 - (p + g) as f64 / 2.0) * rest;
        let df = ((p - j) * (g - j - 1)) as f64;
        let pv = chi2_sf(stat, df);
        if j == 0 {
            first = pv;
            out.metrics.push(Metric::new("wilks", t!("Lambda de Wilks"), (-rest).exp()));
            out.metrics.push(Metric::new("p", t!("Valor p"), pv).format(Nf::PValue));
        }
        e.push(vec![names[j].as_str().into(), values[j].into(), (values[j] / total).into(), (values[j] / (1.0 + values[j])).sqrt().into(), (-rest).exp().into(), stat.into(), df.into(), pv.into()]);
    }
    out.metrics.push(Metric::new("n", t!("Observaciones"), n).format(Nf::Integer));

    let confusion = |id: &str, title: &str, v: &[usize]| {
        let mut heads = f.levels.clone();
        heads.push(t!("Acierto").into());
        let t = grid(id, title, t!("Grupo real"), &f.levels, &heads, |a, b| {
            let c = |b: usize| codes.iter().zip(v).filter(|(x, y)| **x == a && **y == b).count();
            if b < g { c(b).into() } else { (c(a) as f64 / size(a) as f64).into() }
        });
        percent(t, &[g + 1])
    };
    if let Some(v) = &fresh {
        out.tables.push(confusion("validated", t!("Clasificación en validación (cada fila, con una regla que no la ha visto)"), v));
    }
    out.tables.push(confusion("own", t!("Clasificación de los propios datos"), &own));
    out.tables.push(e);
    let sd: Vec<f64> = (0..p).map(|j| w[(j, j)].sqrt()).collect();
    out.tables.push(grid("standard", t!("Coeficientes tipificados"), t!("Variable"), &q.columns, &names, |i, j| (coef[j][i] * sd[i]).into()));
    let grand: Vec<f64> = (0..p).map(|j| (0..n).map(|i| at(i, j)).sum::<f64>() / n as f64).collect();
    let mut with: Vec<String> = q.columns.clone();
    with.push(t!("(Constante)").into());
    out.tables.push(grid("raw", t!("Coeficientes sin tipificar"), t!("Variable"), &with, &names, |i, j| if i < p { coef[j][i].into() } else { (-(0..p).map(|m| coef[j][m] * grand[m]).sum::<f64>()).into() }));
    let score = |j: usize, row: &dyn Fn(usize) -> f64| (0..p).map(|m| coef[j][m] * (row(m) - grand[m])).sum::<f64>();
    if !q.quadratic {
        // Linear classification functions: the largest one names the group.
        let l = &rule.roots[0];
        let m = Mat::from_fn(p, g, |i, j| rule.means[j][i]);
        let c = backward(l.as_ref(), forward(l.as_ref(), m.as_ref()).as_ref());
        out.tables.push(grid("classification", t!("Funciones de clasificación (gana el grupo con el valor mayor)"), t!("Variable"), &with, &f.levels, |i, j| {
            if i < p { c[(i, j)].into() } else { (rule.priors[j].ln() - 0.5 * (0..p).map(|a| c[(a, j)] * m[(a, j)]).sum::<f64>()).into() }
        }));
    }
    let missed: Vec<usize> = (0..n).filter(|i| own[*i] != codes[*i]).collect();
    let mut bad = ResultTable::new("missed", t!("Filas mal clasificadas"), &[(t!("Fila"), Nf::Integer), (t!("Grupo real"), Nf::Auto), (t!("Asignado a"), Nf::Auto), (t!("Probabilidad"), Nf::Percent)]);
    for i in &missed {
        bad.push(vec![(rows[known[*i]] + 1).into(), f.levels[codes[*i]].as_str().into(), f.levels[own[*i]].as_str().into(), post[*i][own[*i]].into()]);
    }
    if !missed.is_empty() {
        out.tables.push(bad);
    }
    let unknown: Vec<usize> = (0..rows.len()).filter(|i| f.codes[rows[*i]].is_none()).collect();
    if !unknown.is_empty() {
        let mut new = ResultTable::new("new", t!("Filas sin grupo, clasificadas"), &[(t!("Fila"), Nf::Integer), (t!("Asignado a"), Nf::Auto), (t!("Probabilidad"), Nf::Percent)]);
        for i in &unknown {
            let v = rule.posterior(&x.iter().map(|c| c[*i]).collect::<Vec<f64>>());
            new.push(vec![(rows[*i] + 1).into(), f.levels[best(&v)].as_str().into(), v[best(&v)].into()]);
        }
        out.tables.insert(0, new);
        out.interpretation.push(tf!("Filas sin grupo que se han clasificado: {}.", unknown.len()));
    }

    match box_m(&at, p, &codes, g) {
        Some((m, _, pv)) => {
            let mut c = check("covariances", t!("Covarianzas iguales entre grupos"), if pv >= 0.001 || q.quadratic { Status::Ok } else { Status::Warn }, if pv >= 0.001 { tf!("La M de Box no detecta diferencias claras ({}).", p_value(pv)) } else if q.quadratic { tf!("Son distintas ({}), y la regla cuadrática lo tiene en cuenta.", p_value(pv)) } else { tf!("Son distintas ({}): prueba la regla cuadrática y compara el acierto en validación.", p_value(pv)) });
            (c.statistic, c.p_value) = (Some(m), Some(pv));
            if pv < 0.001 && !q.quadratic {
                c.action = action(t!("Usar la regla cuadrática"), "models.discriminant", json!({ "quadratic": true }));
            }
            out.assumptions.push(c);
        }
        None => out.assumptions.push(check("covariances", t!("Covarianzas iguales entre grupos"), Status::Warn, t!("Hay pocas filas en algún grupo para comprobarlo."))),
    }
    let least = (0..g).map(size).min().unwrap_or(0);
    out.assumptions.push(check("sizes", t!("Filas en cada grupo"), if least >= 20.max(p + 1) { Status::Ok } else { Status::Warn }, tf!("El grupo más pequeño tiene {} filas para {} variables.", least, p)));

    let rate = hits(fresh.as_deref().unwrap_or(&own));
    out.interpretation.insert(0, if first < 0.05 { tf!("Las variables distinguen los grupos ({}).", p_value(first)) } else { tf!("Las variables no distinguen los grupos ({}).", p_value(first)) });
    out.interpretation.insert(1, tf!("La regla acierta el {} de las filas; asignar siempre el grupo más frecuente acertaría el {}.", pct(rate, 1), pct(blind, 1)));
    let mut top: Vec<usize> = (0..p).collect();
    top.sort_by(|a, b| (coef[0][*b] * sd[*b]).abs().total_cmp(&(coef[0][*a] * sd[*a]).abs()));
    out.interpretation.insert(2, tf!("La primera función recoge el {} de la separación; pesan sobre todo {}.", pct(values[0] / total, 1), top.iter().take(3).map(|i| format!("{} ({})", q.columns[*i], num(coef[0][*i] * sd[*i], 2))).collect::<Vec<_>>().join(", ")));

    let s: Vec<Vec<f64>> = (0..k.min(2)).map(|j| (0..n).map(|i| score(j, &|m| at(i, m))).collect()).collect();
    let of = |c: usize, v: &[f64]| codes.iter().zip(v).filter(|(k, _)| **k == c).map(|(_, v)| *v).collect::<Vec<f64>>();
    if k >= 2 {
        let points = (0..g).map(|c| PointSet::new(&f.levels[c], &of(c, &s[0]), &of(c, &s[1]))).collect();
        out.charts.push(Chart::new("map", t!("Filas en las dos primeras funciones"), ChartData::Scatter { points, lines: vec![], bands: vec![], markers: vec![], vectors: vec![] }).labels(&tf!("Función 1 ({})", pct(values[0] / total, 1)), &tf!("Función 2 ({})", pct(values[1] / total, 1))));
    } else {
        let boxes = (0..g).map(|c| stataxis_stats::descriptive::box_group(&f.levels[c], &of(c, &s[0]))).collect();
        out.charts.push(Chart::new("map", t!("Función discriminante en cada grupo"), ChartData::Box { groups: boxes }).labels(&q.group, t!("Función 1")));
    }
    let series = (0..k.min(3)).map(|j| BarSeries { name: names[j].clone(), values: (0..p).map(|i| coef[j][i] * sd[i]).collect(), ..Default::default() }).collect();
    out.charts.push(Chart::new("coefficients", t!("Peso de cada variable"), ChartData::Bar { categories: q.columns.clone(), series, horizontal: p > 6, stacked: false, markers: vec![], lines: vec![] }).labels("", t!("Coeficiente tipificado")));
    let share: Vec<Vec<f64>> = (0..g).map(|a| (0..g).map(|b| codes.iter().zip(fresh.as_deref().unwrap_or(&own)).filter(|(x, y)| **x == a && **y == b).count() as f64 / size(a) as f64).collect()).collect();
    out.charts.push(Chart::new("confusion", t!("Proporción de cada grupo real asignada a cada grupo"), ChartData::Heatmap { x: f.levels.clone(), y: f.levels.clone(), values: share, min: 0.0, max: 1.0 }).labels(t!("Asignado a"), t!("Grupo real")).section(Section::Diagnostics));
    Ok(out)
}
