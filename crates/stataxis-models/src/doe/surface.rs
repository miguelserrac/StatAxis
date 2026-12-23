//! Response surface: the polynomial of second order, its stationary point and
//! the best conditions inside the region that was explored.

use super::contour::contour;
use super::designs::Order;
use super::{climb, directions, starts};
use crate::analysis::{action, check, check_alpha, residual_charts};
use crate::anova::fit_summary;
use crate::curve::normal_residuals;
use crate::effects::equation;
use crate::formula::{quote, Design};
use crate::linear::{self, LinearFit};
use faer::Mat;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{auto, num, p_value, pct};
use stataxis_core::{t, tf, AnalysisResult, Cell, Chart, ChartData, LineSeries, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, RunContext, StatError, Status, Table};
use stataxis_stats::dist::{f_sf, t_quantile};
use stataxis_stats::linalg::{eigen_symmetric, from_columns, least_squares, solve};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Aim {
    #[default]
    Max,
    Min,
    Target,
}

fn default_alpha() -> f64 {
    0.05
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SurfaceParams {
    pub response: String,
    /// Factores numéricos (de 1 a 8).
    pub factors: Vec<String>,
    #[serde(default)]
    pub order: Order,
    #[serde(default)]
    pub goal: Aim,
    /// Valor buscado de la respuesta cuando el objetivo es un valor concreto.
    #[serde(default)]
    pub target: Option<f64>,
    #[serde(default = "default_alpha")]
    pub alpha: f64,
}

/// Model in coded units with what is needed to go back to the natural ones.
pub(crate) struct Surface {
    pub factors: Vec<String>,
    pub center: Vec<f64>,
    pub half: Vec<f64>,
    /// Region explored, in coded units.
    pub low: Vec<f64>,
    pub high: Vec<f64>,
    pub radius: f64,
    pub terms: Vec<Vec<usize>>,
    pub design: Design,
    pub fit: LinearFit,
    /// Coded factors of every run.
    pub z: Vec<Vec<f64>>,
}

fn terms(k: usize, order: Order) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = (0..k).map(|i| vec![i]).collect();
    if order != Order::Linear {
        out.extend((0..k).flat_map(|i| (i + 1..k).map(move |j| vec![i, j])));
    }
    if order == Order::Quadratic {
        out.extend((0..k).map(|i| vec![i, i]));
    }
    out
}

/// Centre and distance of the levels coded as -1 and 1. In a central composite
/// design those are the ones of the factorial part and not the axial ones.
fn coding(v: &[f64]) -> (f64, f64) {
    let mut l = v.to_vec();
    l.sort_by(f64::total_cmp);
    l.dedup_by(|a, b| (*a - *b).abs() < 1e-9 * a.abs().max(1.0));
    let (lo, hi) = (l[0], l[l.len() - 1]);
    let center = (lo + hi) / 2.0;
    let close = |a: f64, b: f64| (a - b).abs() < 0.01 * (hi - lo);
    if l.len() == 5 && close(l[2], center) && close(l[1] + l[3], 2.0 * center) {
        return (l[2], (l[3] - l[1]) / 2.0);
    }
    (center, (hi - lo) / 2.0)
}

impl Surface {
    pub fn new(table: &Table, response: &str, factors: &[String], order: Order, alpha: f64) -> Result<Self> {
        let k = factors.len();
        if !(1..=8).contains(&k) {
            return Err(StatError::invalid(t!("Elige entre 1 y 8 factores numéricos.")));
        }
        if factors.iter().any(|f| f == response) || (1..k).any(|i| factors[..i].contains(&factors[i])) {
            return Err(StatError::invalid(t!("La respuesta y los factores deben ser columnas distintas.")));
        }
        let y = table.numeric(response)?;
        let x = factors.iter().map(|f| table.numeric(f)).collect::<Result<Vec<_>>>()?;
        let rows: Vec<usize> = (0..y.len()).filter(|i| y[*i].is_finite() && x.iter().all(|c| c[*i].is_finite())).collect();
        let terms = terms(k, order);
        if rows.len() < terms.len() + 2 {
            return Err(StatError::insufficient(response, terms.len() + 2, rows.len()));
        }
        let (mut center, mut half) = (vec![], vec![]);
        for (c, name) in x.iter().zip(factors) {
            let v: Vec<f64> = rows.iter().map(|i| c[*i]).collect();
            let (m, h) = coding(&v);
            if !(h > 0.0) {
                return Err(StatError::invalid(tf!("«{}» es constante.", name)));
            }
            if order == Order::Quadratic && v.iter().all(|x| ((x - m).abs() - h).abs() < 1e-9 * h) {
                return Err(StatError::invalid(tf!("«{}» solo tiene dos niveles: con ellos no se puede estimar su efecto cuadrático. Usa el modelo con interacciones.", name)));
            }
            center.push(m);
            half.push(h);
        }
        let z: Vec<Vec<f64>> = rows.iter().map(|i| (0..k).map(|j| (x[j][*i] - center[j]) / half[j]).collect()).collect();
        let bound = |j: usize, f: fn(f64, f64) -> f64, s: f64| z.iter().map(|r| r[j]).fold(s, f);
        let low = (0..k).map(|j| bound(j, f64::min, f64::INFINITY)).collect();
        let high = (0..k).map(|j| bound(j, f64::max, f64::NEG_INFINITY)).collect();
        let radius = z.iter().map(|r| r.iter().map(|v| v * v).sum::<f64>().sqrt()).fold(0.0, f64::max);
        let mut names = vec![t!("(Intercepto)").to_string()];
        names.extend(terms.iter().map(|t| match t[..] {
            [i, j] if i == j => format!("{}^2", factors[i]),
            [i, j] => format!("{}:{}", factors[i], factors[j]),
            _ => factors[t[0]].clone(),
        }));
        let model: Vec<Vec<f64>> = z.iter().map(|r| row(&terms, r)).collect();
        let design = Design {
            names,
            x: Mat::from_fn(rows.len(), terms.len() + 1, |i, j| model[i][j]),
            y: rows.iter().map(|i| y[*i]).collect(),
            response: response.into(),
            intercept: true,
            rows,
            owner: std::iter::once(None).chain((0..terms.len()).map(Some)).collect(),
        };
        let fit = linear::fit(&design, None, false, alpha)?;
        Ok(Self { factors: factors.to_vec(), center, half, low, high, radius, terms, design, fit, z })
    }

    pub fn at(&self, z: &[f64]) -> (f64, f64) {
        self.fit.at(&row(&self.terms, z))
    }

    pub fn mean(&self, z: &[f64]) -> f64 {
        let term = |t: &Vec<usize>| t.iter().map(|i| z[*i]).product::<f64>();
        self.fit.coefficients[0].estimate + self.terms.iter().zip(&self.fit.coefficients[1..]).map(|(t, c)| term(t) * c.estimate).sum::<f64>()
    }

    pub fn natural(&self, z: &[f64]) -> Vec<f64> {
        z.iter().zip(&self.center).zip(&self.half).map(|((z, c), h)| c + z * h).collect()
    }

    /// Back to the region covered by the runs: the box and the sphere.
    pub fn inside(&self, z: &mut [f64]) {
        for (j, v) in z.iter_mut().enumerate() {
            *v = v.clamp(self.low[j], self.high[j]);
        }
        let r = z.iter().map(|v| v * v).sum::<f64>().sqrt();
        if r > self.radius {
            z.iter_mut().for_each(|v| *v *= self.radius / r);
        }
    }

    /// Coefficients of the same polynomial in natural units.
    fn natural_coefficients(&self) -> Vec<f64> {
        let b: Vec<f64> = self.fit.coefficients.iter().map(|c| c.estimate).collect();
        let mut out = vec![0.0; b.len()];
        out[0] = b[0];
        let place = |t: &[usize]| self.terms.iter().position(|x| x == t).map(|p| p + 1);
        for (t, b) in self.terms.iter().zip(&b[1..]) {
            let a: Vec<(f64, f64)> = t.iter().map(|i| (-self.center[*i] / self.half[*i], 1.0 / self.half[*i])).collect();
            if let [i, j] = t[..] {
                out[0] += b * a[0].0 * a[1].0;
                out[place(&[i]).unwrap_or(0)] += b * a[0].1 * a[1].0;
                out[place(&[j]).unwrap_or(0)] += b * a[0].0 * a[1].1;
                out[place(t).unwrap_or(0)] += b * a[0].1 * a[1].1;
            } else {
                out[0] += b * a[0].0;
                out[place(t).unwrap_or(0)] += b * a[0].1;
            }
        }
        out
    }

    /// Best point of the region for a function of the coded factors.
    pub fn best(&self, f: &dyn Fn(&[f64]) -> f64) -> (Vec<f64>, f64) {
        let k = self.factors.len();
        let begin: Vec<Vec<f64>> = starts(k).into_iter().map(|s| s.iter().enumerate().map(|(j, v)| (self.low[j] + self.high[j]) / 2.0 + v * (self.high[j] - self.low[j]) / 2.0).collect()).collect();
        climb(&begin, &directions(k), 0.5, &|z| self.inside(z), f)
    }

    /// Contours of a function for the most influential pairs of factors, with
    /// the others at a chosen point.
    pub fn contours(&self, out: &mut AnalysisResult, at: &[f64], what: &str, f: &dyn Fn(&[f64]) -> f64) {
        let k = self.factors.len();
        let weight = |i: usize| {
            let mut z = at.to_vec();
            let v: Vec<f64> = (0..=10).map(|s| { z[i] = self.low[i] + (self.high[i] - self.low[i]) * f64::from(s) / 10.0; f(&z) }).collect();
            v.iter().copied().fold(f64::NEG_INFINITY, f64::max) - v.iter().copied().fold(f64::INFINITY, f64::min)
        };
        let mut top: Vec<usize> = (0..k).collect();
        top.sort_by(|a, b| weight(*b).total_cmp(&weight(*a)));
        top.truncate(3);
        top.sort_unstable();
        for (a, i) in top.iter().enumerate() {
            for j in &top[a + 1..] {
                let (i, j) = (*i, *j);
                let code = |v: f64, c: usize| (v - self.center[c]) / self.half[c];
                let height = |x: f64, y: f64| { let mut z = at.to_vec(); z[i] = code(x, i); z[j] = code(y, j); f(&z) };
                let range = |c: usize| (self.center[c] + self.low[c] * self.half[c], self.center[c] + self.high[c] * self.half[c]);
                let best = self.natural(at);
                let runs: Vec<Vec<f64>> = self.z.iter().map(|z| self.natural(z)).collect();
                let column = |c: usize| runs.iter().map(|r| r[c]).collect::<Vec<_>>();
                let points = vec![PointSet::new(t!("Corridas"), &column(i), &column(j)), PointSet::new(t!("Óptimo"), &[best[i]], &[best[j]])];
                let rest: Vec<String> = (0..k).filter(|c| *c != i && *c != j).map(|c| format!("{} = {}", self.factors[c], auto(best[c]))).collect();
                let title = if rest.is_empty() { what.to_string() } else { tf!("{} con {}", what, rest.join(", ")) };
                out.charts.push(Chart::new(&format!("contour:{}:{}", self.factors[i], self.factors[j]), title, contour(range(i), range(j), points, vec![], &height)).labels(&self.factors[i], &self.factors[j]));
            }
        }
    }
}

fn row(terms: &[Vec<usize>], z: &[f64]) -> Vec<f64> {
    std::iter::once(1.0).chain(terms.iter().map(|t| t.iter().map(|i| z[*i]).product())).collect()
}

/// Sum of squares and degrees of freedom of the runs repeated at one point.
pub(crate) fn pure_error(points: &[Vec<f64>], y: &[f64]) -> (f64, f64) {
    let mut groups: BTreeMap<Vec<i64>, Vec<f64>> = BTreeMap::new();
    for (p, y) in points.iter().zip(y) {
        groups.entry(p.iter().map(|v| (v * 1e6).round() as i64).collect()).or_default().push(*y);
    }
    groups.values().fold((0.0, 0.0), |(ss, df), g| {
        let m = g.iter().sum::<f64>() / g.len() as f64;
        (ss + g.iter().map(|y| (y - m).powi(2)).sum::<f64>(), df + g.len() as f64 - 1.0)
    })
}

/// Residual sum of squares of the intercept and the chosen terms.
fn left(s: &Surface, keep: &dyn Fn(&[usize]) -> bool) -> Result<(f64, usize)> {
    let chosen: Vec<usize> = std::iter::once(0).chain(s.terms.iter().enumerate().filter(|(_, t)| keep(t)).map(|(i, _)| i + 1)).collect();
    let cols: Vec<Vec<f64>> = chosen.iter().map(|j| (0..s.design.n()).map(|i| s.design.x[(i, *j)]).collect()).collect();
    let (b, _) = least_squares(from_columns(&cols).as_ref(), &s.design.y, t!("la superficie de respuesta"))?;
    Ok(((0..s.design.n()).map(|i| (s.design.y[i] - cols.iter().zip(&b).map(|(c, b)| c[i] * b).sum::<f64>()).powi(2)).sum(), chosen.len() - 1))
}

pub fn surface(table: &Table, p: &SurfaceParams, _: &RunContext) -> Result<AnalysisResult> {
    check_alpha(p.alpha)?;
    if p.goal == Aim::Target && p.target.is_none() {
        return Err(StatError::invalid(t!("Indica el valor buscado de la respuesta.")));
    }
    let s = Surface::new(table, &p.response, &p.factors, p.order, p.alpha)?;
    let (n, k, f) = (s.design.n(), p.factors.len(), &s.fit);
    let mut out = AnalysisResult::new(Module::Models, tf!("Superficie de respuesta · {}", p.response));
    out.subtitle = match p.order {
        Order::Linear => t!("Modelo lineal").into(),
        Order::Interactions => t!("Modelo con interacciones").into(),
        Order::Quadratic => t!("Modelo cuadrático completo").to_string(),
    };
    let natural = s.natural_coefficients();
    out.equation = equation(&p.response, s.design.names.iter().map(String::as_str).zip(natural.iter().copied()));

    // Analysis of variance by groups of terms.
    let y = &s.design.y;
    let my = y.iter().sum::<f64>() / n as f64;
    let sst: f64 = y.iter().map(|y| (y - my).powi(2)).sum();
    let sse: f64 = f.residuals.iter().map(|e| e * e).sum();
    let mse = sse / f.df_residual;
    let mut a = ResultTable::new("anova", t!("Análisis de varianza"), &[(t!("Fuente"), Nf::Auto), (t!("Suma de cuadrados"), Nf::Auto), (t!("gl"), Nf::Integer), (t!("Cuadrado medio"), Nf::Auto), ("F", Nf::Auto), (t!("Valor p"), Nf::PValue)]);
    let mut line = |name: &str, ss: f64, df: f64, against: Option<(f64, f64)>| {
        let test = against.filter(|a| a.0 > 0.0 && df > 0.0).map(|(m, d)| (ss / df / m, f_sf(ss / df / m, df, d)));
        a.push(vec![name.into(), ss.into(), df.into(), (ss / df).into(), test.map(|t| t.0).into(), test.map(|t| t.1).into()]);
        test.map(|t| t.1)
    };
    line(t!("Modelo"), sst - sse, s.terms.len() as f64, Some((mse, f.df_residual)));
    let (l1, d1) = left(&s, &|t| t.len() == 1)?;
    line(&format!("  {}", t!("Lineal")), sst - l1, d1 as f64, Some((mse, f.df_residual)));
    if p.order != Order::Linear && k > 1 {
        let (l2, d2) = left(&s, &|t| t.len() == 1 || t[0] != t[1])?;
        line(&format!("  {}", t!("Interacciones")), l1 - l2, (d2 - d1) as f64, Some((mse, f.df_residual)));
        if p.order == Order::Quadratic {
            line(&format!("  {}", t!("Cuadrados")), l2 - sse, (s.terms.len() - d2) as f64, Some((mse, f.df_residual)));
        }
    } else if p.order == Order::Quadratic {
        line(&format!("  {}", t!("Cuadrados")), l1 - sse, (s.terms.len() - d1) as f64, Some((mse, f.df_residual)));
    }
    line(t!("Residuo"), sse, f.df_residual, None);
    let (pe, dpe) = pure_error(&s.z, y);
    let dl = f.df_residual - dpe;
    let lack = if dpe > 0.0 && dl > 0.0 && pe > 0.0 {
        let q = line(&format!("  {}", t!("Falta de ajuste")), sse - pe, dl, Some((pe / dpe, dpe)));
        line(&format!("  {}", t!("Error puro")), pe, dpe, None);
        q
    } else {
        None
    };
    line(t!("Total"), sst, n as f64 - 1.0, None);

    let mut c = ResultTable::new("coefficients", t!("Coeficientes"), &[(t!("Término"), Nf::Auto), (t!("En unidades codificadas"), Nf::Auto), (t!("Error est."), Nf::Auto), ("t", Nf::Auto), (t!("Valor p"), Nf::PValue), (t!("En unidades naturales"), Nf::Fine)]);
    for (x, natural) in f.coefficients.iter().zip(&natural) {
        c.push(vec![x.name.as_str().into(), x.estimate.into(), x.std_error.into(), x.t.into(), x.p_value.into(), (*natural).into()]);
    }
    let mut code = ResultTable::new("coding", t!("Codificación de los factores"), &[(t!("Factor"), Nf::Auto), ("-1", Nf::Fine), ("0", Nf::Fine), ("1", Nf::Fine)]);
    for j in 0..k {
        code.push(vec![p.factors[j].as_str().into(), (s.center[j] - s.half[j]).into(), s.center[j].into(), (s.center[j] + s.half[j]).into()]);
    }

    // Best point of the region.
    let score = |z: &[f64]| {
        let v = s.mean(z);
        match p.goal {
            Aim::Max => v,
            Aim::Min => -v,
            Aim::Target => -(v - p.target.unwrap_or(0.0)).abs(),
        }
    };
    let (z, _) = s.best(&score);
    let (m, se) = s.at(&z);
    let q = t_quantile(1.0 - p.alpha / 2.0, f.df_residual);
    let best = s.natural(&z);
    let mut o = ResultTable::new("optimum", t!("Condiciones óptimas dentro de la región explorada"), &[(t!("Factor"), Nf::Auto), (t!("Valor"), Nf::Fine), (t!("Codificado"), Nf::Auto), (t!("Mínimo explorado"), Nf::Fine), (t!("Máximo explorado"), Nf::Fine)]);
    for j in 0..k {
        o.push(vec![p.factors[j].as_str().into(), best[j].into(), z[j].into(), (s.center[j] + s.low[j] * s.half[j]).into(), (s.center[j] + s.high[j] * s.half[j]).into()]);
    }
    out.metrics = vec![
        Metric::new("r2", "R²", f.r_squared),
        Metric::new("adj_r2", t!("R² ajustado"), f.adj_r_squared),
        Metric::new("f_p", "p (F)", f.f_p_value).format(Nf::PValue),
        Metric::new("sigma", t!("Error est. residual"), f.sigma),
        Metric::new("optimum", t!("Respuesta en el óptimo"), m),
        Metric::new("n", t!("Observaciones"), n).format(Nf::Integer),
    ];
    out.interpretation.push(tf!("El modelo explica el {} de la variación de {} ({}).", pct(f.r_squared, 1), p.response, p_value(f.f_p_value)));
    let list = |v: &[f64]| p.factors.iter().zip(v).map(|(n, v)| format!("{n} = {}", auto(*v))).collect::<Vec<_>>().join(", ");
    let goal = match p.goal {
        Aim::Max => tf!("El máximo de {} dentro de la región explorada se espera con {}", p.response, list(&best)),
        Aim::Min => tf!("El mínimo de {} dentro de la región explorada se espera con {}", p.response, list(&best)),
        Aim::Target => tf!("{} se acerca más a {} con {}", p.response, auto(p.target.unwrap_or(0.0)), list(&best)),
    };
    let wide = q * (se * se + f.sigma * f.sigma).sqrt();
    out.interpretation.push(tf!("{}: {}, con un intervalo de predicción de {} a {}.", goal, auto(m), auto(m - wide), auto(m + wide)));
    out.tables = vec![o, a, c];

    // Canonical analysis of the quadratic surface.
    let coef = |t: &[usize]| s.terms.iter().position(|x| x == t).map_or(0.0, |i| f.coefficients[i + 1].estimate);
    if p.order == Order::Quadratic {
        let b = Mat::from_fn(k, k, |i, j| if i == j { coef(&[i, i]) } else { coef(&[i.min(j), i.max(j)]) / 2.0 });
        let g = Mat::from_fn(k, 1, |i, _| -coef(&[i]) / 2.0);
        let (values, vectors) = eigen_symmetric(b.as_ref())?;
        let largest = values.iter().fold(0.0, |a: f64, v| a.max(v.abs()));
        if let Ok(x) = solve(b.as_ref(), g.as_ref(), t!("la superficie de respuesta")) {
            let x: Vec<f64> = (0..k).map(|i| x[(i, 0)]).collect();
            let r = x.iter().map(|v| v * v).sum::<f64>().sqrt();
            let (up, down) = (values.iter().any(|v| *v > 0.0), values.iter().any(|v| *v < 0.0));
            let kind = if up && down { t!("Punto de silla") } else if up { t!("Mínimo") } else { t!("Máximo") };
            let mut st = ResultTable::new("stationary", t!("Punto estacionario"), &[(t!("Factor"), Nf::Auto), (t!("Valor"), Nf::Fine), (t!("Codificado"), Nf::Auto)]);
            for (j, v) in s.natural(&x).into_iter().enumerate() {
                st.push(vec![p.factors[j].as_str().into(), v.into(), x[j].into()]);
            }
            st.push(vec![p.response.as_str().into(), s.at(&x).0.into(), Cell::Null]);
            out.tables.push(st);
            let low = if up { t!("mínimo") } else { t!("máximo") };
            let far = r > s.radius * 1.0001;
            out.interpretation.push(match (up && down, far) {
                (true, _) => tf!("El punto estacionario es un punto de silla ({}): la respuesta sube en unas direcciones y baja en otras, así que lo mejor está en el borde de la región.", list(&s.natural(&x))),
                (false, true) => tf!("La superficie tiene su {} fuera de la región explorada ({}): para confirmarlo hay que experimentar en esa dirección.", low, list(&s.natural(&x))),
                (false, false) => tf!("La superficie tiene su {} dentro de la región explorada ({}).", low, list(&s.natural(&x))),
            });
            if values.iter().any(|v| v.abs() < 0.1 * largest) {
                out.interpretation.push(t!("En alguna dirección la superficie es casi plana: hay una cresta con muchas condiciones casi igual de buenas; elige la más barata o segura.").into());
            }
            out.metrics.insert(4, Metric::new("stationary", t!("Punto estacionario"), kind));
        }
        let mut head = vec![(t!("Valor propio"), Nf::Auto)];
        head.extend(p.factors.iter().map(|f| (f.as_str(), Nf::Auto)));
        let mut e = ResultTable::new("canonical", t!("Análisis canónico (direcciones en unidades codificadas)"), &head);
        for (j, v) in values.iter().enumerate() {
            let mut r: Vec<Cell> = vec![(*v).into()];
            r.extend((0..k).map(|i| Cell::from(vectors[(i, j)])));
            e.push(r);
        }
        out.tables.push(e);
    }
    out.tables.push(code);

    // Charts: contours, one factor at a time and residuals.
    if k > 1 {
        s.contours(&mut out, &z, &p.response, &|z| s.mean(z));
    }
    let x: Vec<f64> = (0..=40).map(|i| -1.0 + f64::from(i) / 20.0).collect();
    let curve = |j: usize| {
        let mut at = z.clone();
        LineSeries::new(&p.factors[j], &x, &x.iter().map(|v| { at[j] = (s.low[j] + s.high[j]) / 2.0 + v * (s.high[j] - s.low[j]) / 2.0; s.mean(&at) }).collect::<Vec<_>>())
    };
    out.charts.push(Chart::new("perturbation", t!("Cada factor con los demás en el óptimo"), ChartData::Line { series: (0..k).map(curve).collect(), bands: vec![], points: vec![], markers: vec![], x_axis: Default::default() }).labels(t!("Del mínimo (-1) al máximo (1) explorado"), &p.response));
    residual_charts(&mut out, &f.fitted, &f.residuals, &f.studentized);
    out.assumptions.extend(normal_residuals(&f.studentized));
    out.assumptions.push(match lack {
        Some(q) if q < p.alpha => {
            let mut c = check("lack_of_fit", t!("Falta de ajuste"), Status::Violated, tf!("El modelo no recoge toda la forma de los datos ({}).", p_value(q)));
            if p.order != Order::Quadratic {
                c.action = action(t!("Usar el modelo cuadrático"), "models.surface", json!({ "order": "quadratic" }));
            }
            c
        }
        Some(q) => check("lack_of_fit", t!("Falta de ajuste"), Status::Ok, tf!("El modelo es compatible con los datos ({}).", p_value(q))),
        None => check("lack_of_fit", t!("Falta de ajuste"), Status::Warn, t!("No hay repeticiones suficientes para comprobar si falta algún término: añade puntos centrales.")),
    });
    if f.df_residual < 4.0 {
        out.assumptions.push(check("df", t!("Grados de libertad"), Status::Warn, tf!("Solo quedan {} grados de libertad para el error: los intervalos son muy anchos.", num(f.df_residual, 0))));
    }
    let formula = format!("{} ~ {}", quote(&p.response), s.terms.iter().map(|t| match t[..] { [i, j] if i == j => format!("I({}^2)", quote(&p.factors[i])), [i, j] => format!("{}:{}", quote(&p.factors[i]), quote(&p.factors[j])), _ => quote(&p.factors[t[0]]) }).collect::<Vec<_>>().join(" + "));
    out.payload = json!({ "fit": fit_summary(&out.title, &formula, "models.surface", &p.response, y, &f.fitted, s.terms.len() + 1) });
    Ok(out)
}
