//! Partial least squares: regression with many correlated predictors.

use super::factors::groups;
use super::{complete, grid};
use crate::analysis::{action, check};
use crate::effects::equation;
use faer::Mat;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{num, pct};
use stataxis_core::{t, tf, AnalysisResult, BarSeries, Chart, ChartData, LineSeries, Marker, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, StatError, Status, Table};
use stataxis_stats::descriptive::{mean, std_dev};
use stataxis_stats::linalg::solve;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PlsParams {
    /// Variables que predicen.
    pub x: Vec<String>,
    /// Una o varias respuestas.
    pub y: Vec<String>,
    /// Número de componentes; vacío, el que mejor predice en validación.
    #[serde(default)]
    pub components: Option<usize>,
    #[serde(default)]
    pub group: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Pls {
    center: (Vec<f64>, Vec<f64>),
    scale: (Vec<f64>, Vec<f64>),
    /// By component.
    pub weights: Vec<Vec<f64>>,
    pub loadings: Vec<Vec<f64>>,
    pub y_loadings: Vec<Vec<f64>>,
    pub scores: Vec<Vec<f64>>,
    /// Variance of each block that each component takes.
    pub taken: Vec<(f64, f64)>,
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// NIPALS on standardised columns.
pub fn fit(x: &[Vec<f64>], y: &[Vec<f64>], k: usize) -> Option<Pls> {
    let stats = |v: &[Vec<f64>]| (v.iter().map(|c| mean(c)).collect::<Vec<f64>>(), v.iter().map(|c| { let s = std_dev(c); if s > 0.0 { s } else { 1.0 } }).collect::<Vec<f64>>());
    let ((mx, sx), (my, sy)) = (stats(x), stats(y));
    let z = |v: &[Vec<f64>], m: &[f64], s: &[f64]| v.iter().zip(m.iter().zip(s)).map(|(c, (m, s))| c.iter().map(|v| (v - m) / s).collect()).collect::<Vec<Vec<f64>>>();
    let (mut ex, mut ey) = (z(x, &mx, &sx), z(y, &my, &sy));
    let energy = |e: &[Vec<f64>]| e.iter().map(|c| dot(c, c)).sum::<f64>();
    let (tx, ty) = (energy(&ex), energy(&ey));
    let mut out = Pls { center: (mx, my), scale: (sx, sy), weights: vec![], loadings: vec![], y_loadings: vec![], scores: vec![], taken: vec![] };
    for _ in 0..k {
        let (bx, by) = (energy(&ex), energy(&ey));
        if bx < 1e-10 * tx || by < 1e-12 * ty {
            break;
        }
        // Start at the response with most variance left.
        let start = (0..ey.len()).fold(0, |a, b| if dot(&ey[b], &ey[b]) > dot(&ey[a], &ey[a]) * (1.0 + 1e-12) { b } else { a });
        let mut u = ey[start].clone();
        let mut w: Vec<f64> = vec![0.0; ex.len()];
        let mut t = vec![];
        for _ in 0..5_000 {
            let mut next: Vec<f64> = ex.iter().map(|c| dot(c, &u)).collect();
            let size = dot(&next, &next).sqrt();
            if size <= 0.0 {
                return None;
            }
            next.iter_mut().for_each(|v| *v /= size);
            t = (0..u.len()).map(|i| ex.iter().zip(&next).map(|(c, w)| c[i] * w).sum()).collect::<Vec<f64>>();
            let moved = next.iter().zip(&w).map(|(a, b)| (a - b).powi(2)).sum::<f64>();
            w = next;
            if ey.len() == 1 || moved < 1e-26 {
                break;
            }
            let q: Vec<f64> = ey.iter().map(|c| dot(c, &t)).collect();
            let qq = dot(&q, &q);
            if qq <= 0.0 {
                break;
            }
            u = (0..u.len()).map(|i| ey.iter().zip(&q).map(|(c, q)| c[i] * q).sum::<f64>() / qq).collect();
        }
        let s = super::sign(w.iter().copied());
        w.iter_mut().for_each(|v| *v *= s);
        t.iter_mut().for_each(|v| *v *= s);
        let tt = dot(&t, &t);
        let p: Vec<f64> = ex.iter().map(|c| dot(c, &t) / tt).collect();
        let q: Vec<f64> = ey.iter().map(|c| dot(c, &t) / tt).collect();
        for (e, l) in [(&mut ex, &p), (&mut ey, &q)] {
            for (c, l) in e.iter_mut().zip(l) {
                c.iter_mut().zip(&t).for_each(|(v, t)| *v -= t * l);
            }
        }
        out.taken.push(((bx - energy(&ex)) / tx, (by - energy(&ey)) / ty));
        out.weights.push(w);
        out.loadings.push(p);
        out.y_loadings.push(q);
        out.scores.push(t);
    }
    (!out.weights.is_empty()).then_some(out)
}

impl Pls {
    /// Coefficients in the units of the data: `[response][variable]`, and the
    /// constant of each response.
    pub fn coefficients(&self, k: usize) -> Result<(Vec<Vec<f64>>, Vec<f64>)> {
        let k = k.min(self.weights.len());
        let (p, m) = (self.center.0.len(), self.center.1.len());
        // B = W (P'W)^-1 Q'
        let pw = Mat::from_fn(k, k, |i, j| dot(&self.loadings[i], &self.weights[j]));
        let q = Mat::from_fn(k, m, |i, j| self.y_loadings[i][j]);
        let r = solve(pw.as_ref(), q.as_ref(), t!("los mínimos cuadrados parciales"))?;
        let b: Vec<Vec<f64>> = (0..m).map(|j| (0..p).map(|i| (0..k).map(|c| self.weights[c][i] * r[(c, j)]).sum::<f64>() * self.scale.1[j] / self.scale.0[i]).collect()).collect();
        let a = b.iter().enumerate().map(|(j, b)| self.center.1[j] - dot(b, &self.center.0)).collect();
        Ok((b, a))
    }

    /// Importance of each variable; above one it matters more than the mean.
    pub fn importance(&self, k: usize) -> Vec<f64> {
        let s: Vec<f64> = (0..k).map(|c| dot(&self.scores[c], &self.scores[c]) * dot(&self.y_loadings[c], &self.y_loadings[c])).collect();
        let total: f64 = s.iter().sum();
        let p = self.center.0.len();
        (0..p).map(|i| (p as f64 * (0..k).map(|c| s[c] * self.weights[c][i].powi(2)).sum::<f64>() / total).sqrt()).collect()
    }
}

fn predict(b: &(Vec<Vec<f64>>, Vec<f64>), x: &[Vec<f64>], i: usize, j: usize) -> f64 {
    b.1[j] + b.0[j].iter().zip(x).map(|(b, c)| b * c[i]).sum::<f64>()
}

/// Squared errors of prediction by number of components and response, leaving
/// out one row in every `parts`.
pub fn press(x: &[Vec<f64>], y: &[Vec<f64>], most: usize, parts: usize) -> Result<Vec<Vec<f64>>> {
    let n = x[0].len();
    let mut out = vec![vec![0.0; y.len()]; most];
    for part in 0..parts {
        let keep = |v: &[Vec<f64>]| v.iter().map(|c| c.iter().enumerate().filter(|(i, _)| i % parts != part).map(|(_, v)| *v).collect()).collect::<Vec<Vec<f64>>>();
        let f = fit(&keep(x), &keep(y), most).ok_or_else(|| StatError::invalid(t!("Alguna respuesta no varía en parte de las filas.")))?;
        for (k, sum) in out.iter_mut().enumerate() {
            let b = f.coefficients(k + 1)?;
            for i in (part..n).step_by(parts) {
                (0..y.len()).for_each(|j| sum[j] += (y[j][i] - predict(&b, x, i, j)).powi(2));
            }
        }
    }
    Ok(out)
}

pub fn partial_least_squares(table: &Table, p: &PlsParams) -> Result<AnalysisResult> {
    if p.x.len() < 2 || p.y.is_empty() {
        return Err(StatError::invalid(t!("Elige al menos dos variables que predicen y una respuesta.")));
    }
    if let Some(c) = p.x.iter().find(|c| p.y.contains(c)) {
        return Err(StatError::invalid(tf!("«{}» no puede ser a la vez respuesta y predictor.", c)));
    }
    let all: Vec<String> = p.x.iter().chain(&p.y).cloned().collect();
    let cols: Vec<&[f64]> = all.iter().map(|c| table.numeric(c)).collect::<Result<_>>()?;
    let count = (0..table.n_rows()).filter(|i| cols.iter().all(|c| c[*i].is_finite())).count();
    // More variables than rows is precisely a case for this method.
    let (rows, v) = if count >= all.len() + 2 {
        complete(table, &all, 3)?
    } else if count >= 6 {
        let rows: Vec<usize> = (0..table.n_rows()).filter(|i| cols.iter().all(|c| c[*i].is_finite())).collect();
        let v: Vec<Vec<f64>> = cols.iter().map(|c| rows.iter().map(|i| c[*i]).collect()).collect();
        if let Some(k) = v.iter().position(|c| !(std_dev(c) > 0.0)) {
            return Err(StatError::invalid(tf!("«{}» es constante en las filas usadas.", all[k])));
        }
        (rows, v)
    } else {
        return Err(StatError::insufficient(t!("los mínimos cuadrados parciales"), 6, count));
    };
    let (x, y) = v.split_at(p.x.len());
    let n = rows.len();
    let parts = if n < 20 { n } else { 10 };
    let limit = p.x.len().min(n - n.div_ceil(parts) - 1);
    let most = limit.min(15).max(p.components.unwrap_or(1).min(limit));
    if p.components.is_some_and(|k| k < 1 || k > limit) {
        return Err(StatError::invalid(tf!("El número de componentes debe estar entre 1 y {}.", limit)));
    }
    let f = fit(x, y, most).ok_or_else(|| StatError::invalid(t!("Las variables no tienen relación con la respuesta.")))?;
    let most = f.weights.len();
    let errors = press(x, y, most, parts)?;
    let total: Vec<f64> = y.iter().map(|c| { let m = mean(c); c.iter().map(|v| (v - m).powi(2)).sum() }).collect();
    let q2 = |k: usize| 1.0 - (0..y.len()).map(|j| errors[k][j] / total[j]).sum::<f64>() / y.len() as f64;
    let top = (0..most).fold(0, |a, b| if q2(b) > q2(a) + 0.005 { b } else { a }) + 1;
    let k = p.components.unwrap_or(top).min(most);
    let b = f.coefficients(k)?;
    let fitted: Vec<Vec<f64>> = (0..y.len()).map(|j| (0..n).map(|i| predict(&b, x, i, j)).collect()).collect();
    let r2: Vec<f64> = (0..y.len()).map(|j| 1.0 - y[j].iter().zip(&fitted[j]).map(|(a, b)| (a - b).powi(2)).sum::<f64>() / total[j]).collect();
    let vip = f.importance(k);
    let sum = |g: fn(&(f64, f64)) -> f64, k: usize| f.taken[..k].iter().map(g).sum::<f64>();

    let mut out = AnalysisResult::new(Module::Models, tf!("Mínimos cuadrados parciales · {}", p.y.join(", ")));
    out.subtitle = if k == 1 { t!("1 componente").into() } else { tf!("{} componentes", k) };
    out.metrics = vec![
        Metric::new("r2", t!("R² del ajuste"), r2.iter().sum::<f64>() / r2.len() as f64).format(Nf::Percent),
        Metric::new("q2", t!("R² en validación"), q2(k - 1)).format(Nf::Percent),
        Metric::new("components", t!("Componentes"), k).format(Nf::Integer),
        Metric::new("x", t!("Varianza de X usada"), sum(|v| v.0, k)).format(Nf::Percent),
        Metric::new("n", t!("Observaciones"), n).format(Nf::Integer),
    ];
    if p.y.len() == 1 {
        out.equation = equation(&p.y[0], std::iter::once((t!("(Intercepto)"), b.1[0])).chain(p.x.iter().map(String::as_str).zip(b.0[0].iter().copied())));
    }
    let mut comp = ResultTable::new("components", t!("Componentes"), &[(t!("Componentes"), Nf::Integer), (t!("Varianza de X"), Nf::Percent), (t!("Varianza de Y"), Nf::Percent), (t!("R² en validación"), Nf::Percent)]);
    for c in 0..most {
        comp.push(vec![(c + 1).into(), sum(|v| v.0, c + 1).into(), sum(|v| v.1, c + 1).into(), q2(c).into()]);
    }
    out.tables.push(comp);
    let mut with = p.x.clone();
    with.insert(0, t!("(Intercepto)").into());
    let mut heads = p.y.clone();
    heads.push("VIP".into());
    out.tables.push(grid("coefficients", t!("Coeficientes"), t!("Variable"), &with, &heads, |i, j| match (i, j) {
        (0, j) if j < y.len() => b.1[j].into(),
        (0, _) => stataxis_core::Cell::Null,
        (i, j) if j < y.len() => b.0[j][i - 1].into(),
        (i, _) => vip[i - 1].into(),
    }));
    let shown: Vec<String> = (1..=k.min(6)).map(|c| tf!("Componente {}", c)).collect();
    out.tables.push(grid("weights", t!("Pesos de las variables"), t!("Variable"), &p.x, &shown, |i, j| f.weights[j][i].into()));
    if y.len() > 1 {
        let mut fits = ResultTable::new("fits", t!("Ajuste de cada respuesta"), &[(t!("Respuesta"), Nf::Auto), ("R²", Nf::Percent), (t!("R² en validación"), Nf::Percent)]);
        for (j, name) in p.y.iter().enumerate() {
            fits.push(vec![name.as_str().into(), r2[j].into(), (1.0 - errors[k - 1][j] / total[j]).into()]);
        }
        out.tables.insert(1, fits);
    }

    let gap = r2.iter().sum::<f64>() / r2.len() as f64 - q2(k - 1);
    let mut c = check("prediction", t!("Predice datos nuevos"), if q2(k - 1) <= 0.0 { Status::Violated } else if gap > 0.15 { Status::Warn } else { Status::Ok }, if q2(k - 1) <= 0.0 { t!("En validación no predice mejor que la media.").to_string() } else if gap > 0.15 { tf!("El ajuste ({}) es bastante mejor que la validación ({}): hay sobreajuste.", pct(q2(k - 1) + gap, 1), pct(q2(k - 1), 1)) } else { tf!("La validación ({}) confirma el ajuste ({}).", pct(q2(k - 1), 1), pct(q2(k - 1) + gap, 1)) });
    if k != top {
        c.action = action(t!("Elegir los componentes por validación"), "models.pls", json!({ "components": null }));
    }
    out.assumptions.push(c);
    // Distance to the centre of the scores and what the components leave out.
    let spread: Vec<f64> = (0..k).map(|c| dot(&f.scores[c], &f.scores[c]) / (n as f64 - 1.0)).collect();
    let t2: Vec<f64> = (0..n).map(|i| (0..k).map(|c| f.scores[c][i].powi(2) / spread[c]).sum()).collect();
    let (nf, kf) = (n as f64, k as f64);
    let line = if n > k + 1 { kf * (nf * nf - 1.0) / (nf * (nf - kf)) * stataxis_stats::dist::f_critical(0.01, kf, nf - kf) } else { f64::INFINITY };
    let far: Vec<usize> = (0..n).filter(|i| t2[*i] > line).collect();
    out.assumptions.push(check("outliers", t!("Filas dentro de lo habitual"), if far.len() as f64 > 0.03 * nf + 1.0 { Status::Warn } else { Status::Ok }, if far.is_empty() { t!("Ninguna fila se aleja del resto (T² de Hotelling al 99 %).").to_string() } else { tf!("Filas alejadas del resto (T² de Hotelling al 99 %): {}.", far.iter().take(10).map(|i| (rows[*i] + 1).to_string()).collect::<Vec<_>>().join(", ")) }));

    out.interpretation.push(if q2(k - 1) > 0.0 { tf!("El modelo predice el {} de la variación de las filas que no ha visto.", pct(q2(k - 1), 1)) } else { t!("El modelo no sirve para predecir: en filas nuevas no mejora a la media.").into() });
    let mut o: Vec<usize> = (0..p.x.len()).collect();
    o.sort_by(|a, b| vip[*b].total_cmp(&vip[*a]));
    let key: Vec<String> = o.iter().filter(|i| vip[**i] >= 1.0).take(6).map(|i| format!("{} ({})", p.x[*i], num(vip[*i], 2))).collect();
    out.interpretation.push(tf!("Las variables más importantes (VIP de 1 o más) son {}.", key.join(", ")));
    let weak: Vec<&str> = o.iter().filter(|i| vip[**i] < 0.5).map(|i| p.x[*i].as_str()).collect();
    if !weak.is_empty() {
        out.interpretation.push(tf!("Aportan muy poco y podrían quitarse: {}.", weak.join(", ")));
    }

    for (j, name) in p.y.iter().enumerate().take(4) {
        let (lo, hi) = y[j].iter().chain(&fitted[j]).fold((f64::INFINITY, f64::NEG_INFINITY), |r, v| (r.0.min(*v), r.1.max(*v)));
        let points = vec![PointSet::new(t!("Observaciones"), &fitted[j], &y[j]).labelled(rows.iter().map(|r| tf!("Fila {}", r + 1)).collect())];
        out.charts.push(Chart::new(&if j == 0 { "observed".to_string() } else { format!("observed:{name}") }, &tf!("{}: observado y predicho", name), ChartData::Scatter { points, lines: vec![LineSeries::new(t!("Igualdad"), &[lo, hi], &[lo, hi])], bands: vec![], markers: vec![], vectors: vec![] }).labels(t!("Predicho"), t!("Observado")));
    }
    let list: Vec<usize> = o.iter().copied().take(25).collect();
    out.charts.push(Chart::new("vip", t!("Importancia de cada variable (VIP)"), ChartData::Bar { categories: list.iter().map(|i| p.x[*i].clone()).collect(), series: vec![BarSeries { name: "VIP".into(), values: list.iter().map(|i| vip[*i]).collect(), ..Default::default() }], horizontal: true, stacked: false, markers: vec![Marker::x(1.0, "1")], lines: vec![] }).labels("VIP", ""));
    let ks: Vec<f64> = (1..=most).map(|c| c as f64).collect();
    if most > 1 {
        let series = vec![LineSeries::new(t!("Ajuste"), &ks, &(1..=most).map(|c| 100.0 * sum(|v| v.1, c)).collect::<Vec<_>>()), LineSeries::new(t!("Validación"), &ks, &(0..most).map(|c| 100.0 * q2(c)).collect::<Vec<_>>())];
        out.charts.push(Chart::new("choice", t!("Elección del número de componentes"), ChartData::Line { series, bands: vec![], points: vec![], markers: vec![Marker::x(k as f64, "")], x_axis: Default::default() }).labels(t!("Componentes"), t!("% de la variación de Y")));
    }
    if k >= 2 {
        let points = groups(table, p.group.as_ref(), &rows, &f.scores[0], &f.scores[1])?;
        let vectors = p.x.iter().enumerate().map(|(i, c)| PointSet::new(c, &[f.weights[0][i]], &[f.weights[1][i]])).collect();
        out.charts.push(Chart::new("scores", t!("Puntuaciones y pesos"), ChartData::Scatter { points, lines: vec![], bands: vec![], markers: vec![], vectors }).labels(&shown[0], &shown[1]));
    }
    Ok(out)
}
