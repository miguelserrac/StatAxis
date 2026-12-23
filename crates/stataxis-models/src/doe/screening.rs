//! Effects of a two-level design: which ones are real, what they are mixed
//! with and whether the response bends between the levels.

use super::designs::word;
use super::surface::pure_error;
use crate::analysis::{check, check_alpha};
use crate::factorial::Goal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::format::{auto, num, p_value};
use stataxis_core::table::ColumnData;
use stataxis_core::{t, tf, AnalysisResult, BarSeries, Cell, Chart, ChartData, LineSeries, Marker, MeanSeries, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, RunContext, StatError, Status, Table};
use stataxis_stats::descriptive::{mean, median};
use stataxis_stats::dist::{norm_quantile, t_quantile, t_two_sided};
use stataxis_stats::linalg::{from_columns, least_squares};

fn default_order() -> usize {
    2
}
fn default_alpha() -> f64 {
    0.05
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ScreeningParams {
    pub response: String,
    /// Factores con dos niveles; los numéricos admiten además un punto central.
    pub factors: Vec<String>,
    /// Orden de las interacciones: 1 solo efectos simples, 2 con las dobles…
    #[serde(default = "default_order")]
    pub order: usize,
    #[serde(default)]
    pub goal: Goal,
    #[serde(default = "default_alpha")]
    pub alpha: f64,
}

struct Factor {
    name: String,
    labels: [String; 2],
    codes: Vec<Option<f64>>,
}

fn factor(t: &Table, name: &str) -> Result<Factor> {
    let two = || StatError::invalid(tf!("«{}» debe tener dos niveles, o tres con el del medio como punto central.", name));
    if let ColumnData::Numeric(v) = &t.column(name)?.data {
        let mut l: Vec<f64> = v.iter().copied().filter(|v| v.is_finite()).collect();
        l.sort_by(f64::total_cmp);
        l.dedup();
        let (lo, hi) = match l[..] {
            [a, b] => (a, b),
            [a, m, b] if (m - (a + b) / 2.0).abs() < 1e-6 * (b - a) => (a, b),
            _ => return Err(two()),
        };
        let code = |v: f64| ((v - (lo + hi) / 2.0) / ((hi - lo) / 2.0)).round();
        return Ok(Factor { name: name.into(), labels: [auto(lo), auto(hi)], codes: v.iter().map(|v| v.is_finite().then(|| code(*v))).collect() });
    }
    let f = t.factor(name)?;
    let used: Vec<usize> = (0..f.levels.len()).filter(|l| f.codes.contains(&Some(*l))).collect();
    let [a, b] = used[..] else { return Err(two()) };
    Ok(Factor { name: name.into(), labels: [f.levels[a].clone(), f.levels[b].clone()], codes: f.codes.iter().map(|c| c.map(|c| if c == a { -1.0 } else { 1.0 })).collect() })
}

struct Effect {
    mask: u32,
    column: Vec<f64>,
    also: Vec<u32>,
    value: f64,
}

/// Lenth's pseudo standard error and its margin of error.
pub fn lenth(effects: &[f64], alpha: f64) -> (f64, f64) {
    let a: Vec<f64> = effects.iter().map(|e| e.abs()).collect();
    let s0 = 1.5 * median(&a);
    let kept: Vec<f64> = a.iter().copied().filter(|v| *v < 2.5 * s0).collect();
    let pse = 1.5 * median(if kept.is_empty() { &a } else { &kept });
    (pse, pse * t_quantile(1.0 - alpha / 2.0, effects.len() as f64 / 3.0))
}

pub fn screening(t: &Table, p: &ScreeningParams, _: &RunContext) -> Result<AnalysisResult> {
    check_alpha(p.alpha)?;
    let k = p.factors.len();
    if !(2..=23).contains(&k) || p.factors.contains(&p.response) || (1..k).any(|i| p.factors[..i].contains(&p.factors[i])) {
        return Err(StatError::invalid(t!("Elige entre 2 y 23 factores distintos de la respuesta.")));
    }
    if !(1..=4).contains(&p.order) {
        return Err(StatError::invalid(t!("El orden de las interacciones debe estar entre 1 y 4.")));
    }
    let factors = p.factors.iter().map(|f| factor(t, f)).collect::<Result<Vec<_>>>()?;
    let y = t.numeric(&p.response)?;
    let rows: Vec<usize> = (0..y.len()).filter(|i| y[*i].is_finite() && factors.iter().all(|f| f.codes[*i].is_some())).collect();
    let code = |i: usize, j: usize| factors[j].codes[i].unwrap_or(0.0);
    let (corners, centers): (Vec<usize>, Vec<usize>) = rows.iter().partition(|i| (0..k).all(|j| code(**i, j) != 0.0));
    if centers.iter().any(|i| (0..k).any(|j| code(*i, j) != 0.0 && !matches!(t.column(&p.factors[j]).map(|c| &c.data), Ok(ColumnData::Categorical { .. })))) {
        return Err(StatError::invalid(t!("Hay corridas con unos factores en el centro y otros en sus extremos: analízalas con la superficie de respuesta.")));
    }
    let n = corners.len();
    if n < 4 {
        return Err(StatError::insufficient(&p.response, 4, n));
    }
    let yc: Vec<f64> = corners.iter().map(|i| y[*i]).collect();

    // One column for every distinguishable effect, simple ones first.
    let mut masks: Vec<u32> = if k <= 16 { (1..1u32 << k).filter(|m| m.count_ones() as usize <= p.order).collect() } else { (0..k).map(|i| 1 << i).collect() };
    if k > 16 && p.order > 1 {
        masks.extend((0..k).flat_map(|i| (i + 1..k).map(move |j| 1u32 << i | 1 << j)));
    }
    masks.sort_by_key(|m| (m.count_ones(), m.reverse_bits().wrapping_neg()));
    let mut kept: Vec<Effect> = vec![];
    let (mut partial, mut lost) = (vec![], vec![]);
    for m in masks {
        let column: Vec<f64> = corners.iter().map(|i| (0..k).filter(|j| m >> j & 1 == 1).map(|j| code(*i, j)).product()).collect();
        let with = |c: &[f64]| c.iter().zip(&column).map(|(a, b)| a * b).sum::<f64>() / n as f64;
        if with(&vec![1.0; n]).abs() > 0.999 {
            lost.push(m);
            continue;
        }
        if let Some(e) = kept.iter_mut().find(|e| with(&e.column).abs() > 0.999) {
            e.also.push(m);
        } else if kept.iter().any(|e| with(&e.column).abs() > 0.25) {
            partial.push(m);
        } else if kept.len() + 1 < n {
            kept.push(Effect { mask: m, column, also: vec![], value: 0.0 });
        } else {
            partial.push(m);
        }
    }
    if (0..k).any(|j| !kept.iter().any(|e| e.mask == 1 << j)) {
        return Err(StatError::invalid(t!("Dos factores cambian siempre a la vez o no hay corridas suficientes: sus efectos no se pueden separar.")));
    }
    let mut cols = vec![vec![1.0; n]];
    cols.extend(kept.iter().map(|e| e.column.clone()));
    let (b, inv) = least_squares(from_columns(&cols).as_ref(), &yc, t!("los efectos del diseño"))?;
    kept.iter_mut().zip(&b[1..]).for_each(|(e, b)| e.value = 2.0 * b);
    let fitted: Vec<f64> = (0..n).map(|i| cols.iter().zip(&b).map(|(c, b)| c[i] * b).sum()).collect();
    let mut sse: f64 = yc.iter().zip(&fitted).map(|(y, f)| (y - f).powi(2)).sum();
    let mut df = (n - cols.len()) as f64;
    let center_values: Vec<f64> = centers.iter().map(|i| y[*i]).collect();
    let (mc, center_ss) = if centers.is_empty() { (f64::NAN, 0.0) } else { let m = mean(&center_values); (m, center_values.iter().map(|v| (v - m).powi(2)).sum()) };
    if centers.len() > 1 {
        sse += center_ss;
        df += centers.len() as f64 - 1.0;
    }
    let points: Vec<Vec<f64>> = corners.iter().map(|i| (0..k).map(|j| code(*i, j)).collect()).collect();
    let repeated = pure_error(&points, &yc).1 > 0.0 || centers.len() > 1;
    // With hardly any degrees of freedom the effects themselves set the scale.
    let by_error = sse > 0.0 && (repeated || df >= 3.0);
    let values: Vec<f64> = kept.iter().map(|e| e.value).collect();
    let (pse, margin) = lenth(&values, p.alpha);
    let s = (sse / df).sqrt();
    let se = |j: usize| 2.0 * s * inv[(j + 1, j + 1)].sqrt();
    let limit = if by_error { t_quantile(1.0 - p.alpha / 2.0, df) * se(0) } else { margin };
    let pv: Vec<f64> = (0..kept.len()).map(|j| if by_error { t_two_sided(kept[j].value / se(j), df) } else { t_two_sided(kept[j].value / pse, values.len() as f64 / 3.0) }).collect();
    let real: Vec<bool> = pv.iter().map(|p_| *p_ < p.alpha).collect();
    let name = |m: u32| (0..k).filter(|j| m >> j & 1 == 1).map(|j| p.factors[j].as_str()).collect::<Vec<_>>().join(" × ");

    let mut out = AnalysisResult::new(Module::Models, tf!("Efectos del diseño · {}", p.response));
    out.subtitle = if by_error { tf!("Error con {} grados de libertad", num(df, 0)) } else { t!("Sin repeticiones: método de Lenth").into() };
    let sst: f64 = { let m = mean(&yc); yc.iter().map(|v| (v - m).powi(2)).sum() };
    let mut order: Vec<usize> = (0..kept.len()).collect();
    order.sort_by(|a, b| kept[*b].value.abs().total_cmp(&kept[*a].value.abs()));
    let mut e = ResultTable::new("effects", t!("Efectos, de mayor a menor"), &[(t!("Efecto"), Nf::Auto), (t!("Valor"), Nf::Auto), (t!("Error est."), Nf::Auto), ("t", Nf::Auto), (t!("Valor p"), Nf::PValue), (t!("% de la variación"), Nf::Percent), (t!("Confundido con"), Nf::Auto)]);
    for j in &order {
        let x = &kept[*j];
        let error = if by_error { se(*j) } else { pse };
        e.push(vec![name(x.mask).into(), x.value.into(), error.into(), (x.value / error).into(), pv[*j].into(), (x.value.powi(2) * n as f64 / 4.0 / sst).into(), x.also.iter().map(|m| name(*m)).collect::<Vec<_>>().join(", ").into()]);
    }
    out.tables.push(e);

    // Curvature between the levels.
    let curve = (!centers.is_empty()).then(|| {
        let gap = mean(&yc) - mc;
        let error = s * (1.0 / n as f64 + 1.0 / centers.len() as f64).sqrt();
        (gap, by_error.then(|| t_two_sided(gap / error, df)))
    });
    if let Some((gap, q)) = curve {
        let mut c = ResultTable::new("curvature", t!("Curvatura"), &[(t!("Media de los extremos"), Nf::Auto), (t!("Media del centro"), Nf::Auto), (t!("Diferencia"), Nf::Auto), (t!("Valor p"), Nf::PValue)]);
        c.push(vec![mean(&yc).into(), mc.into(), gap.into(), q.into()]);
        out.tables.push(c);
        out.assumptions.push(match q {
            Some(q) if q < p.alpha => check("curvature", t!("Curvatura"), Status::Violated, tf!("La respuesta en el centro se aparta de la recta entre los extremos ({}): añade puntos axiales y ajusta una superficie de respuesta.", p_value(q))),
            Some(q) => check("curvature", t!("Curvatura"), Status::Ok, tf!("El centro queda donde predicen los extremos ({}).", p_value(q))),
            None => check("curvature", t!("Curvatura"), Status::Warn, tf!("El centro difiere de los extremos en {}, pero sin repeticiones no se puede contrastar.", auto(gap))),
        });
    } else {
        out.assumptions.push(check("curvature", t!("Curvatura"), Status::Warn, t!("Sin puntos centrales no se puede saber si la respuesta es recta entre los niveles.")));
    }
    let mixed = kept.iter().any(|e| real[kept.iter().position(|x| x.mask == e.mask).unwrap_or(0)] && !e.also.is_empty());
    if kept.iter().any(|e| !e.also.is_empty()) || !lost.is_empty() || !partial.is_empty() {
        let text = if mixed { t!("Algún efecto significativo comparte estimación con otros: mira la columna «Confundido con» y confírmalo con más corridas.") } else if partial.is_empty() { t!("Algunos efectos comparten estimación, pero ninguno de los significativos.") } else { t!("Algunas interacciones están confundidas en parte con los efectos y no se han estimado: si son grandes, sesgan los efectos simples.") };
        out.assumptions.push(check("aliases", t!("Efectos confundidos"), Status::Warn, text));
    } else {
        out.assumptions.push(check("aliases", t!("Efectos confundidos"), Status::Ok, t!("Todos los efectos pedidos se estiman por separado.")));
    }
    if !by_error {
        out.assumptions.push(check("sparsity", t!("Pocos efectos reales"), Status::Warn, t!("Sin repeticiones el error se estima con los efectos pequeños: solo vale si la mayoría de los efectos son nulos.")));
    }

    let found: Vec<String> = order.iter().filter(|j| real[**j]).map(|j| format!("{} ({})", name(kept[*j].mask), auto(kept[*j].value))).collect();
    out.interpretation.push(if found.is_empty() { t!("Ningún efecto se distingue del error.").into() } else { tf!("Efectos significativos: {}. Cada valor es lo que cambia la respuesta al pasar del nivel bajo al alto.", found.join("; ")) });
    let model: Vec<&Effect> = kept.iter().zip(&real).filter(|(_, r)| **r).map(|(e, _)| e).collect();
    let base = b[0];
    let predict = |z: &[f64]| base + model.iter().map(|e| e.value / 2.0 * (0..k).filter(|j| e.mask >> j & 1 == 1).map(|j| z[j]).product::<f64>()).sum::<f64>();
    if p.goal != Goal::None && !model.is_empty() {
        // Factors out of the model do not matter.
        let active: Vec<usize> = (0..k).filter(|j| model.iter().any(|e| e.mask >> j & 1 == 1)).collect();
        if active.len() <= 16 {
            let at = |s: usize| { let mut z = vec![0.0; k]; active.iter().enumerate().for_each(|(a, j)| z[*j] = if s >> a & 1 == 1 { 1.0 } else { -1.0 }); z };
            let sign = if p.goal == Goal::Max { 1.0 } else { -1.0 };
            let best = (0..1usize << active.len()).max_by(|a, b| (sign * predict(&at(*a))).total_cmp(&(sign * predict(&at(*b))))).unwrap_or(0);
            let z = at(best);
            let mut o = ResultTable::new("best", t!("Mejores niveles"), &[(t!("Factor"), Nf::Auto), (t!("Nivel"), Nf::Auto)]);
            for (j, f) in factors.iter().enumerate() {
                o.push(vec![f.name.as_str().into(), if z[j] == 0.0 { t!("Indiferente").into() } else { Cell::from(f.labels[usize::from(z[j] > 0.0)].as_str()) }]);
            }
            let list: Vec<String> = active.iter().map(|j| format!("{} = {}", factors[*j].name, factors[*j].labels[usize::from(z[*j] > 0.0)])).collect();
            out.interpretation.push(tf!("La mejor combinación es {}: se espera {} = {}.", list.join(", "), p.response, auto(predict(&z))));
            out.metrics.push(Metric::new("best", t!("Respuesta con los mejores niveles"), predict(&z)));
            out.tables.push(o);
        }
    }
    let explained: f64 = model.iter().map(|e| e.value.powi(2) * n as f64 / 4.0).sum::<f64>() / sst;
    let mut metrics = vec![
        Metric::new("significant", t!("Efectos significativos"), found.len()).format(Nf::Integer),
        Metric::new("effects", t!("Efectos estimados"), kept.len()).format(Nf::Integer),
        Metric::new("explained", t!("Variación explicada por ellos"), explained).format(Nf::Percent),
        Metric::new("limit", t!("Límite de significación"), limit),
        if by_error { Metric::new("sigma", t!("Error est. residual"), s) } else { Metric::new("pse", t!("Error de Lenth (PSE)"), pse) },
        Metric::new("n", t!("Corridas"), rows.len()).format(Nf::Integer),
    ];
    metrics.append(&mut out.metrics);
    out.metrics = metrics;

    let shown: Vec<usize> = order.iter().copied().take(30).collect();
    let bar = |yes: bool| shown.iter().map(|j| if real[*j] == yes { kept[*j].value.abs() } else { f64::NAN }).collect::<Vec<_>>();
    out.charts.push(Chart::new("pareto", t!("Diagrama de Pareto de los efectos"), ChartData::Bar { categories: shown.iter().map(|j| name(kept[*j].mask)).collect(), series: vec![BarSeries::new(t!("Significativo"), bar(true)), BarSeries::new(t!("No significativo"), bar(false))], horizontal: true, stacked: true, markers: vec![Marker::x(limit, t!("Límite"))], lines: vec![] }).labels(t!("Efecto en valor absoluto"), ""));
    let m = kept.len() as f64;
    let mut half: Vec<(f64, f64, usize)> = order.iter().rev().enumerate().map(|(i, j)| (kept[*j].value.abs(), norm_quantile(0.5 + 0.5 * (i as f64 + 0.5) / m), *j)).collect();
    let set = |label: &str, yes: bool| { let s: Vec<&(f64, f64, usize)> = half.iter().filter(|h| real[h.2] == yes).collect(); PointSet::new(label, &s.iter().map(|h| h.0).collect::<Vec<_>>(), &s.iter().map(|h| h.1).collect::<Vec<_>>()).labelled(s.iter().map(|h| name(kept[h.2].mask)).collect()) };
    let sets = vec![set(t!("No significativo"), false), set(t!("Significativo"), true)];
    half.retain(|h| !real[h.2]);
    let slope = half.iter().map(|h| h.0 * h.1).sum::<f64>() / half.iter().map(|h| h.1 * h.1).sum::<f64>().max(1e-300);
    let top = sets.iter().flat_map(|s| &s.y).copied().fold(0.0, f64::max);
    let line = if slope > 0.0 { vec![LineSeries::new(t!("Solo error"), &[0.0, slope * top], &[0.0, top]).dashed()] } else { vec![] };
    out.charts.push(Chart::new("half_normal", t!("Papel seminormal de los efectos"), ChartData::Scatter { points: sets, lines: line, bands: vec![], markers: vec![], vectors: vec![] }).labels(t!("Efecto en valor absoluto"), t!("Cuantil seminormal")));
    let average = |j: usize, s: f64| mean(&corners.iter().zip(&yc).filter(|(i, _)| code(**i, j) == s).map(|(_, y)| *y).collect::<Vec<_>>());
    let nothing = || vec![f64::NAN; 2];
    let series = (0..k).map(|j| MeanSeries { name: p.factors[j].clone(), mean: vec![average(j, -1.0), average(j, 1.0)], low: nothing(), high: nothing() }).collect();
    out.charts.push(Chart::new("main", t!("Efectos simples"), ChartData::Means { categories: vec![t!("Nivel bajo").into(), t!("Nivel alto").into()], series, legend: String::new() }).labels("", &p.response));
    for j in order.iter().filter(|j| real[**j] && kept[**j].mask.count_ones() == 2).take(3) {
        let mask = kept[*j].mask;
        let (a, c) = (mask.trailing_zeros() as usize, 31 - mask.leading_zeros() as usize);
        let cell = |sa: f64, sc: f64| { let v: Vec<f64> = corners.iter().zip(&yc).filter(|(i, _)| code(**i, a) == sa && code(**i, c) == sc).map(|(_, y)| *y).collect(); if v.is_empty() { f64::NAN } else { mean(&v) } };
        let series = [-1.0, 1.0].iter().enumerate().map(|(l, sc)| MeanSeries { name: factors[c].labels[l].clone(), mean: vec![cell(-1.0, *sc), cell(1.0, *sc)], low: nothing(), high: nothing() }).collect();
        out.charts.push(Chart::new(&format!("interaction:{}", word(mask)), tf!("Interacción {}", name(mask)), ChartData::Means { categories: factors[a].labels.to_vec(), series, legend: factors[c].name.clone() }).labels(&factors[a].name, &p.response));
    }
    if !partial.is_empty() {
        let mut s = ResultTable::new("skipped", t!("Interacciones confundidas en parte, sin estimar"), &[(t!("Efecto"), Nf::Auto)]);
        partial.iter().take(60).for_each(|m| s.push(vec![name(*m).into()]));
        out.tables.push(s);
    }
    Ok(out)
}
