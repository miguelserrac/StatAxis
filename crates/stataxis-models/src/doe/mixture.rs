//! Mixtures: the response depends on the proportions, which add to a constant.

use super::climb;
use super::contour::{contour, position, proportions, TALL};
use super::surface::{pure_error, Aim};
use crate::analysis::{action, check, check_alpha, residual_charts};
use crate::anova::fit_summary;
use crate::curve::normal_residuals;
use crate::effects::equation;
use crate::formula::Design;
use crate::linear;
use faer::Mat;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{auto, p_value, pct};
use stataxis_core::{t, tf, AnalysisResult, Chart, ChartData, LineSeries, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, RunContext, StatError, Status, Table};
use stataxis_stats::dist::{f_sf, t_quantile};
use stataxis_stats::linalg::{from_columns, least_squares};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Blend {
    Linear,
    #[default]
    Quadratic,
    /// Cuadrático con los productos de tres componentes.
    SpecialCubic,
}

impl Blend {
    fn label(self) -> &'static str {
        match self {
            Self::Linear => t!("Lineal"),
            Self::Quadratic => t!("Cuadrático"),
            Self::SpecialCubic => t!("Cúbico especial"),
        }
    }
    /// The same name inside a sentence.
    fn word(self) -> &'static str {
        match self {
            Self::Linear => t!("lineal"),
            Self::Quadratic => t!("cuadrático"),
            Self::SpecialCubic => t!("cúbico especial"),
        }
    }
}

fn default_alpha() -> f64 {
    0.05
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MixtureParams {
    pub response: String,
    /// Componentes, cuya suma es la misma en todas las filas.
    pub components: Vec<String>,
    #[serde(default)]
    pub model: Blend,
    #[serde(default)]
    pub goal: Aim,
    #[serde(default)]
    pub target: Option<f64>,
    #[serde(default = "default_alpha")]
    pub alpha: f64,
}

fn terms(q: usize, model: Blend) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = (0..q).map(|i| vec![i]).collect();
    if model >= Blend::Quadratic {
        out.extend((0..q).flat_map(|i| (i + 1..q).map(move |j| vec![i, j])));
    }
    if model == Blend::SpecialCubic {
        out.extend((0..q).flat_map(|i| (i + 1..q).flat_map(move |j| (j + 1..q).map(move |l| vec![i, j, l]))));
    }
    out
}

fn row(terms: &[Vec<usize>], x: &[f64]) -> Vec<f64> {
    terms.iter().map(|t| t.iter().map(|i| x[*i]).product()).collect()
}

pub fn mixture(t: &Table, p: &MixtureParams, _: &RunContext) -> Result<AnalysisResult> {
    check_alpha(p.alpha)?;
    let q = p.components.len();
    if !(2..=8).contains(&q) || p.components.contains(&p.response) {
        return Err(StatError::invalid(t!("Elige entre 2 y 8 componentes distintos de la respuesta.")));
    }
    if p.goal == Aim::Target && p.target.is_none() {
        return Err(StatError::invalid(t!("Indica el valor buscado de la respuesta.")));
    }
    let y = t.numeric(&p.response)?;
    let c = p.components.iter().map(|c| t.numeric(c)).collect::<Result<Vec<_>>>()?;
    let rows: Vec<usize> = (0..y.len()).filter(|i| y[*i].is_finite() && c.iter().all(|c| c[*i].is_finite())).collect();
    let total = rows.first().map_or(0.0, |i| c.iter().map(|c| c[*i]).sum::<f64>());
    if !(total > 0.0) || rows.iter().any(|i| (c.iter().map(|c| c[*i]).sum::<f64>() - total).abs() > 0.006 * total || c.iter().any(|c| c[*i] < 0.0)) {
        return Err(StatError::invalid(t!("Los componentes deben ser positivos y sumar lo mismo en todas las filas (por ejemplo, 1 o 100).")));
    }
    let x: Vec<Vec<f64>> = rows.iter().map(|i| { let s: f64 = c.iter().map(|c| c[*i]).sum(); c.iter().map(|c| c[*i] / s).collect() }).collect();
    let yv: Vec<f64> = rows.iter().map(|i| y[*i]).collect();
    let n = yv.len();
    let ts = terms(q, p.model);
    if n < ts.len() + 1 {
        return Err(StatError::insufficient(&p.response, ts.len() + 1, n));
    }
    let model: Vec<Vec<f64>> = x.iter().map(|x| row(&ts, x)).collect();
    let names: Vec<String> = ts.iter().map(|t| t.iter().map(|i| p.components[*i].as_str()).collect::<Vec<_>>().join(":")).collect();
    let design = Design { names, x: Mat::from_fn(n, ts.len(), |i, j| model[i][j]), y: yv.clone(), response: p.response.clone(), intercept: false, rows, owner: (0..ts.len()).map(Some).collect() };
    let f = linear::fit(&design, None, false, p.alpha)?;
    let my = yv.iter().sum::<f64>() / n as f64;
    let sst: f64 = yv.iter().map(|y| (y - my).powi(2)).sum();
    let sse: f64 = f.residuals.iter().map(|e| e * e).sum();
    let mse = sse / f.df_residual;
    let r2 = 1.0 - sse / sst;
    let dfm = ts.len() as f64 - 1.0;
    let fm = (sst - sse) / dfm / mse;
    let pm = f_sf(fm, dfm, f.df_residual);
    let predict = |x: &[f64]| f.at(&row(&ts, x));

    let mut out = AnalysisResult::new(Module::Models, tf!("Diseño de mezclas · {}", p.response));
    out.subtitle = tf!("Modelo {} de {} componentes", p.model.word(), q);
    out.equation = equation(&p.response, design.names.iter().map(String::as_str).zip(f.coefficients.iter().map(|c| c.estimate)));
    // What every model adds to the previous one.
    let mut m = ResultTable::new("models", t!("Qué aporta cada modelo"), &[(t!("Modelo"), Nf::Auto), (t!("Suma de cuadrados"), Nf::Auto), (t!("gl"), Nf::Integer), ("F", Nf::Auto), (t!("Valor p"), Nf::PValue), ("R²", Nf::Percent), (t!("Error est. residual"), Nf::Auto)]);
    let mut before = (sst, 1usize);
    let mut advice = None;
    for b in [Blend::Linear, Blend::Quadratic, Blend::SpecialCubic] {
        let ts = terms(q, b);
        if ts.len() >= n || ts.len() == before.1 {
            continue;
        }
        let cols: Vec<Vec<f64>> = (0..ts.len()).map(|j| x.iter().map(|x| ts[j].iter().map(|i| x[*i]).product()).collect()).collect();
        let Ok((beta, _)) = least_squares(from_columns(&cols).as_ref(), &yv, t!("el modelo de la mezcla")) else { break };
        let left: f64 = (0..n).map(|i| (yv[i] - cols.iter().zip(&beta).map(|(c, b)| c[i] * b).sum::<f64>()).powi(2)).sum();
        let (df, dfe) = ((ts.len() - before.1) as f64, (n - ts.len()) as f64);
        let stat = (before.0 - left).max(0.0) / df / (left / dfe);
        let pv = f_sf(stat, df, dfe);
        if pv < p.alpha {
            advice = Some(b);
        }
        m.push(vec![b.label().into(), (before.0 - left).into(), df.into(), stat.into(), pv.into(), (1.0 - left / sst).into(), (left / dfe).sqrt().into()]);
        before = (left, ts.len());
    }
    let mut co = ResultTable::new("coefficients", t!("Coeficientes (componentes en proporción de 0 a 1)"), &[(t!("Término"), Nf::Auto), (t!("Estimación"), Nf::Auto), (t!("Error est."), Nf::Auto), ("t", Nf::Auto), (t!("Valor p"), Nf::PValue)]);
    for c in &f.coefficients {
        co.push(vec![c.name.as_str().into(), c.estimate.into(), c.std_error.into(), c.t.into(), c.p_value.into()]);
    }

    // Best mixture between the proportions that were tried.
    let bound = |j: usize, f: fn(f64, f64) -> f64, s: f64| x.iter().map(|r| r[j]).fold(s, f);
    let low: Vec<f64> = (0..q).map(|j| bound(j, f64::min, 1.0)).collect();
    let high: Vec<f64> = (0..q).map(|j| bound(j, f64::max, 0.0)).collect();
    let score = |z: &[f64]| {
        if z.iter().enumerate().any(|(j, v)| *v < low[j] - 1e-12 || *v > high[j] + 1e-12) {
            return f64::NEG_INFINITY;
        }
        let v = predict(z).0;
        match p.goal {
            Aim::Max => v,
            Aim::Min => -v,
            Aim::Target => -(v - p.target.unwrap_or(0.0)).abs(),
        }
    };
    let moves: Vec<Vec<f64>> = (0..q).flat_map(|i| (i + 1..q).map(move |j| (0..q).map(|c| if c == i { 1.0 } else if c == j { -1.0 } else { 0.0 }).collect())).collect();
    let mean: Vec<f64> = (0..q).map(|j| x.iter().map(|r| r[j]).sum::<f64>() / n as f64).collect();
    let mut begin = x.clone();
    begin.push(mean.clone());
    let (best, _) = climb(&begin, &moves, 0.1, &|_| {}, &score);
    let (value, se) = predict(&best);
    let wide = t_quantile(1.0 - p.alpha / 2.0, f.df_residual) * (se * se + mse).sqrt();
    let mut o = ResultTable::new("optimum", t!("Mejor mezcla entre las proporciones probadas"), &[(t!("Componente"), Nf::Auto), (t!("Cantidad"), Nf::Fine), (t!("Proporción"), Nf::Percent), (t!("Mínimo probado"), Nf::Percent), (t!("Máximo probado"), Nf::Percent)]);
    for j in 0..q {
        o.push(vec![p.components[j].as_str().into(), (best[j] * total).into(), best[j].into(), low[j].into(), high[j].into()]);
    }
    out.metrics = vec![
        Metric::new("r2", "R²", r2),
        Metric::new("adj_r2", t!("R² ajustado"), 1.0 - mse / (sst / (n as f64 - 1.0))),
        Metric::new("f_p", "p (F)", pm).format(Nf::PValue),
        Metric::new("sigma", t!("Error est. residual"), mse.sqrt()),
        Metric::new("optimum", t!("Respuesta con la mejor mezcla"), value),
        Metric::new("n", t!("Observaciones"), n).format(Nf::Integer),
    ];
    let list = p.components.iter().zip(&best).map(|(c, v)| format!("{c} {}", pct(*v, 1))).collect::<Vec<_>>().join(", ");
    out.interpretation.push(tf!("El modelo explica el {} de la variación de {} ({}).", pct(r2, 1), p.response, p_value(pm)));
    out.interpretation.push(tf!("La mejor mezcla es {}: se espera {} = {}, con un intervalo de predicción de {} a {}.", list, p.response, auto(value), auto(value - wide), auto(value + wide)));
    if p.model >= Blend::Quadratic {
        let pairs: Vec<String> = f.coefficients.iter().zip(&ts).filter(|(c, t)| t.len() == 2 && c.p_value < p.alpha).map(|(c, t)| tf!("{} y {} ({})", p.components[t[0]], p.components[t[1]], if c.estimate > 0.0 { t!("sinergia: juntos dan más que por separado") } else { t!("antagonismo: juntos dan menos que por separado") })).collect();
        if !pairs.is_empty() {
            out.interpretation.push(tf!("Se combinan de forma no lineal: {}.", pairs.join("; ")));
        }
    }

    if q >= 3 {
        // With more than three components, the ones that change the response most.
        let reach = |j: usize| { let v: Vec<f64> = trace(&mean, j, low[j], high[j]).iter().map(|(_, z)| predict(z).0).collect(); v.iter().copied().fold(f64::NEG_INFINITY, f64::max) - v.iter().copied().fold(f64::INFINITY, f64::min) };
        let mut top: Vec<usize> = (0..q).collect();
        top.sort_by(|a, b| reach(*b).total_cmp(&reach(*a)));
        top.truncate(3);
        top.sort_unstable();
        let rest: f64 = 1.0 - (0..q).filter(|j| !top.contains(j)).map(|j| best[j]).sum::<f64>();
        if rest > 0.05 {
            let full = |a: f64, b: f64| { let mut z = best.clone(); proportions(a, b).iter().zip(&top).for_each(|(v, j)| z[*j] = v * rest); z };
            let at = position(&top.iter().map(|j| best[*j]).collect::<Vec<_>>());
            let mut points = vec![];
            if q == 3 {
                let at: Vec<(f64, f64)> = x.iter().map(|x| position(x)).collect();
                points.push(PointSet::new(t!("Corridas"), &at.iter().map(|a| a.0).collect::<Vec<_>>(), &at.iter().map(|a| a.1).collect::<Vec<_>>()));
            }
            points.push(PointSet::new(t!("Óptimo"), &[at.0], &[at.1]));
            let others: Vec<String> = (0..q).filter(|j| !top.contains(j)).map(|j| format!("{} = {}", p.components[j], pct(best[j], 1))).collect();
            let title = if others.is_empty() { p.response.clone() } else { tf!("{} con {}", p.response, others.join(", ")) };
            out.charts.push(Chart::new("contour", title, contour((0.0, 1.0), (0.0, TALL), points, top.iter().map(|j| p.components[*j].clone()).collect(), &|a, b| predict(&full(a, b)).0)));
        }
    }
    let series = (0..q).map(|j| { let v = trace(&mean, j, low[j], high[j]); LineSeries::new(&p.components[j], &v.iter().map(|v| 100.0 * v.0).collect::<Vec<_>>(), &v.iter().map(|v| predict(&v.1).0).collect::<Vec<_>>()) }).collect();
    out.charts.push(Chart::new("trace", t!("Al cambiar un componente y mantener la proporción entre los demás"), ChartData::Line { series, bands: vec![], points: vec![], markers: vec![], x_axis: Default::default() }).labels(t!("% del componente"), &p.response));
    residual_charts(&mut out, &f.fitted, &f.residuals, &f.studentized);
    out.assumptions.extend(normal_residuals(&f.studentized));
    let (pe, dpe) = pure_error(&x, &yv);
    let dl = f.df_residual - dpe;
    out.assumptions.push(if dpe > 0.0 && dl > 0.0 && pe > 0.0 {
        let q = f_sf((sse - pe).max(0.0) / dl / (pe / dpe), dl, dpe);
        if q < p.alpha { check("lack_of_fit", t!("Falta de ajuste"), Status::Violated, tf!("El modelo no recoge toda la forma de los datos ({}).", p_value(q))) } else { check("lack_of_fit", t!("Falta de ajuste"), Status::Ok, tf!("El modelo es compatible con los datos ({}).", p_value(q))) }
    } else {
        check("lack_of_fit", t!("Falta de ajuste"), Status::Warn, t!("No hay mezclas repetidas o distintas suficientes para comprobar si falta algún término."))
    });
    if let Some(b) = advice.filter(|b| *b != p.model) {
        let mut c = check("degree", t!("Grado del modelo"), if b > p.model { Status::Violated } else { Status::Warn }, if b > p.model { tf!("El modelo {} mejora el ajuste de forma significativa.", b.word()) } else { tf!("Con el modelo {} bastaría.", b.word()) });
        c.action = action(t!("Usar ese modelo"), "models.mixture", json!({ "model": b }));
        out.assumptions.push(c);
    }
    out.tables = vec![o, m, co];
    out.payload = json!({ "fit": fit_summary(&out.title, &out.subtitle, "models.mixture", &p.response, &yv, &f.fitted, ts.len()) });
    Ok(out)
}

/// Mixtures along the line from the centre to one component.
fn trace(center: &[f64], j: usize, low: f64, high: f64) -> Vec<(f64, Vec<f64>)> {
    (0..=40)
        .map(|i| {
            let v = low + (high - low) * f64::from(i) / 40.0;
            let left = 1.0 - center[j];
            (v, center.iter().enumerate().map(|(c, m)| if c == j { v } else if left > 0.0 { m * (1.0 - v) / left } else { 0.0 }).collect())
        })
        .collect()
}
