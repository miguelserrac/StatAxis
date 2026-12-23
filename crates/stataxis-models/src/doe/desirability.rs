//! Several responses at once: each one turns into a desirability between 0
//! and 1 and the best conditions maximise their weighted geometric mean.

use super::designs::Order;
use super::surface::{Aim, Surface};
use crate::analysis::{check, check_alpha};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::format::{auto, num, pct};
use stataxis_core::{t, tf, AnalysisResult, BarSeries, Chart, ChartData, Metric, Module, NumberFormat as Nf, Result, ResultTable, RunContext, StatError, Status, Table};

fn one() -> f64 {
    1.0
}
fn default_alpha() -> f64 {
    0.05
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ResponseGoal {
    pub column: String,
    #[serde(default)]
    pub goal: Aim,
    /// Valor a partir del cual la respuesta empieza a ser aceptable; vacío para el mínimo observado.
    #[serde(default)]
    pub low: Option<f64>,
    /// Valor buscado si el objetivo es un valor concreto; vacío para el punto medio.
    #[serde(default)]
    pub target: Option<f64>,
    /// Valor a partir del cual ya no mejora; vacío para el máximo observado.
    #[serde(default)]
    pub high: Option<f64>,
    /// Exponente: más de 1 exige acercarse al objetivo.
    #[serde(default = "one")]
    pub weight: f64,
    /// Importancia frente a las demás respuestas.
    #[serde(default = "one")]
    pub importance: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DesirabilityParams {
    pub responses: Vec<ResponseGoal>,
    pub factors: Vec<String>,
    #[serde(default)]
    pub order: Order,
    #[serde(default = "default_alpha")]
    pub alpha: f64,
}

struct Scale {
    goal: Aim,
    low: f64,
    target: f64,
    high: f64,
    weight: f64,
}

impl Scale {
    /// Position before clipping: negative when the response is unacceptable.
    fn raw(&self, y: f64) -> f64 {
        match self.goal {
            Aim::Max => (y - self.low) / (self.high - self.low),
            Aim::Min => (self.high - y) / (self.high - self.low),
            Aim::Target if y <= self.target => (y - self.low) / (self.target - self.low),
            Aim::Target => (self.high - y) / (self.high - self.target),
        }
    }
    fn at(&self, y: f64) -> f64 {
        self.raw(y).clamp(0.0, 1.0).powf(self.weight)
    }
}

pub fn desirability(t: &Table, p: &DesirabilityParams, ctx: &RunContext) -> Result<AnalysisResult> {
    check_alpha(p.alpha)?;
    if p.responses.is_empty() || p.responses.len() > 12 {
        return Err(StatError::invalid(t!("Elige entre 1 y 12 respuestas.")));
    }
    let mut models = vec![];
    let mut scales = vec![];
    for r in &p.responses {
        let s = Surface::new(t, &r.column, &p.factors, p.order, p.alpha)?;
        let (lo, hi) = s.design.y.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), y| (a.min(*y), b.max(*y)));
        let (low, high) = (r.low.unwrap_or(lo), r.high.unwrap_or(hi));
        let target = r.target.unwrap_or((low + high) / 2.0);
        if low >= high || r.goal == Aim::Target && !(low < target && target < high) {
            return Err(StatError::invalid(tf!("Los límites de «{}» deben ir de menor a mayor, con el objetivo entre ellos.", r.column)));
        }
        if !(r.weight > 0.0 && r.importance > 0.0) {
            return Err(StatError::invalid(t!("El peso y la importancia deben ser positivos.")));
        }
        scales.push(Scale { goal: r.goal, low, target, high, weight: r.weight });
        models.push(s);
        ctx.check()?;
    }
    let first = &models[0];
    let k = p.factors.len();
    let predict = |z: &[f64]| -> Vec<f64> {
        let x = first.natural(z);
        models.iter().map(|m| m.mean(&(0..k).map(|j| (x[j] - m.center[j]) / m.half[j]).collect::<Vec<_>>())).collect()
    };
    let weight: f64 = p.responses.iter().map(|r| r.importance).sum();
    let overall = |y: &[f64]| y.iter().zip(&scales).zip(&p.responses).map(|((y, s), r)| r.importance / weight * s.at(*y).ln()).sum::<f64>().exp();
    // Where nothing is acceptable, the way out is to be less wrong.
    let score = |z: &[f64]| {
        let y = predict(z);
        let d = overall(&y);
        if d > 0.0 { d } else { y.iter().zip(&scales).map(|(y, s)| s.raw(*y).min(0.0)).sum::<f64>() }
    };
    let (z, _) = first.best(&score);
    let y = predict(&z);
    let d = overall(&y);
    let best = first.natural(&z);

    let mut out = AnalysisResult::new(Module::Models, t!("Deseabilidad de varias respuestas"));
    out.subtitle = p.responses.iter().map(|r| r.column.as_str()).collect::<Vec<_>>().join(", ");
    let mut f = ResultTable::new("factors", t!("Condiciones óptimas dentro de la región explorada"), &[(t!("Factor"), Nf::Auto), (t!("Valor"), Nf::Fine), (t!("Codificado"), Nf::Auto)]);
    for j in 0..k {
        f.push(vec![p.factors[j].as_str().into(), best[j].into(), z[j].into()]);
    }
    let mut r = ResultTable::new("responses", t!("Respuestas en el óptimo"), &[(t!("Respuesta"), Nf::Auto), (t!("Objetivo"), Nf::Auto), (t!("Desde"), Nf::Auto), (t!("Hasta"), Nf::Auto), (t!("Predicción"), Nf::Auto), (t!("Deseabilidad"), Nf::Auto), ("R²", Nf::Percent)]);
    let mut single = vec![];
    for (i, g) in p.responses.iter().enumerate() {
        let s = &scales[i];
        let goal = match g.goal {
            Aim::Max => t!("Máximo").to_string(),
            Aim::Min => t!("Mínimo").to_string(),
            Aim::Target => auto(s.target),
        };
        single.push(s.at(y[i]));
        r.push(vec![g.column.as_str().into(), goal.into(), s.low.into(), s.high.into(), y[i].into(), single[i].into(), models[i].fit.r_squared.into()]);
    }
    out.tables = vec![f, r];
    out.metrics = vec![
        Metric::new("desirability", t!("Deseabilidad conjunta"), d).tone(if d > 0.6 { Status::Ok } else if d > 0.0 { Status::Warn } else { Status::Violated }),
        Metric::new("worst", t!("Peor deseabilidad"), single.iter().copied().fold(1.0, f64::min)),
        Metric::new("responses", t!("Respuestas"), p.responses.len()).format(Nf::Integer),
        Metric::new("n", t!("Observaciones"), first.design.n()).format(Nf::Integer),
    ];
    let list = p.factors.iter().zip(&best).map(|(n, v)| format!("{n} = {}", auto(*v))).collect::<Vec<_>>().join(", ");
    out.interpretation.push(if d > 0.0 { tf!("La mejor solución conjunta es {}, con una deseabilidad de {} sobre 1.", list, num(d, 3)) } else { tf!("Ninguna condición cumple todos los límites a la vez; la menos mala es {}. Relaja algún límite.", list) });
    if d > 0.0 && p.responses.len() > 1 {
        let worst = (0..single.len()).min_by(|a, b| single[*a].total_cmp(&single[*b])).unwrap_or(0);
        out.interpretation.push(tf!("La respuesta que más se sacrifica es {} (deseabilidad {}).", p.responses[worst].column, num(single[worst], 3)));
    }
    let mut names: Vec<String> = p.responses.iter().map(|r| r.column.clone()).collect();
    names.push(t!("Conjunta").into());
    single.push(d);
    out.charts.push(Chart::new("desirability", t!("Deseabilidad de cada respuesta"), ChartData::Bar { categories: names, series: vec![BarSeries::new(t!("Deseabilidad"), single)], horizontal: true, stacked: false, markers: vec![], lines: vec![] }).labels(t!("Deseabilidad"), ""));
    if k > 1 {
        first.contours(&mut out, &z, t!("Deseabilidad conjunta"), &|z| overall(&predict(z)));
    }
    for (m, g) in models.iter().zip(&p.responses) {
        let ok = m.fit.f_p_value < p.alpha && m.fit.adj_r_squared > 0.5;
        out.assumptions.push(check(&format!("model:{}", g.column), &tf!("Modelo de {}", g.column), if ok { Status::Ok } else { Status::Warn }, if ok { tf!("Explica el {} de la variación.", pct(m.fit.r_squared, 1)) } else { tf!("Explica poco ({} ajustado): su predicción en el óptimo no es fiable.", pct(m.fit.adj_r_squared, 1)) }));
    }
    Ok(out)
}
