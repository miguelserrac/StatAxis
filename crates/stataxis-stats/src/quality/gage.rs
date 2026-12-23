//! Repeatability and reproducibility of a measurement system by analysis of
//! variance, with parts crossed with operators or nested within them.

use super::control::note;
use super::range_constants;
use crate::descriptive::{mean, std_dev};
use crate::dist::f_sf;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::format::{num, p_value, pct};
use stataxis_core::{t, tf, AnalysisResult, BarSeries, Cell, Chart, ChartData, LineSeries, MeanSeries, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, StatError, Status, Table};

fn default_pool() -> f64 {
    0.25
}
fn default_multiple() -> f64 {
    6.0
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GageParams {
    pub measure: String,
    pub part: String,
    pub operator: String,
    /// Cada operador mide piezas distintas, como en un ensayo destructivo.
    #[serde(default)]
    pub nested: bool,
    /// Tolerancia: diferencia entre los límites de especificación.
    #[serde(default)]
    pub tolerance: Option<f64>,
    /// La interacción se elimina si su valor p supera este.
    #[serde(default = "default_pool")]
    pub pool: f64,
    /// Desviaciones típicas que abarca la variación.
    #[serde(default = "default_multiple")]
    pub multiple: f64,
}

pub fn gage(table: &Table, p: &GageParams) -> Result<AnalysisResult> {
    if p.part == p.operator || p.measure == p.part || p.measure == p.operator {
        return Err(StatError::invalid(t!("La medida, la pieza y el operador deben ser columnas distintas.")));
    }
    if p.tolerance.is_some_and(|t| !(t > 0.0)) {
        return Err(StatError::invalid(t!("La tolerancia debe ser positiva.")));
    }
    if !(p.multiple > 0.0) {
        return Err(StatError::invalid(t!("El número de desviaciones típicas debe ser positivo.")));
    }
    let y = table.numeric(&p.measure)?;
    let (parts, ops) = (table.factor(&p.part)?, table.factor(&p.operator)?);
    let mut cells = vec![vec![Vec::<f64>::new(); parts.levels.len()]; ops.levels.len()];
    for i in 0..y.len() {
        if let (true, Some(a), Some(b)) = (y[i].is_finite(), parts.codes[i], ops.codes[i]) {
            cells[b][a].push(y[i]);
        }
    }
    // Parts of each operator, by position.
    let shown: Vec<Vec<usize>> = cells.iter().map(|c| (0..c.len()).filter(|a| !p.nested || !c[*a].is_empty()).collect()).collect();
    let (o, a) = (cells.len(), shown.first().map_or(0, Vec::len));
    let r = cells.first().and_then(|c| shown[0].first().map(|k| c[*k].len())).unwrap_or(0);
    if o < 2 || a < 2 || r < 2 {
        return Err(StatError::invalid(t!("Hacen falta al menos dos operadores, dos piezas y dos medidas de cada pieza por operador.")));
    }
    if shown.iter().any(|s| s.len() != a) || cells.iter().zip(&shown).any(|(c, s)| s.iter().any(|k| c[*k].len() != r)) {
        return Err(StatError::invalid(if p.nested { t!("El estudio debe ser equilibrado: el mismo número de piezas por operador y de medidas por pieza.") } else { t!("El estudio debe ser equilibrado: cada operador mide todas las piezas el mismo número de veces.") }));
    }
    let (fo, fa, fr) = (o as f64, a as f64, r as f64);
    let cell = |b: usize, k: usize| &cells[b][shown[b][k]];
    let cm: Vec<Vec<f64>> = (0..o).map(|b| (0..a).map(|k| mean(cell(b, k))).collect()).collect();
    let om: Vec<f64> = cm.iter().map(|c| mean(c)).collect();
    let pm: Vec<f64> = (0..a).map(|k| cm.iter().map(|c| c[k]).sum::<f64>() / fo).collect();
    let g = mean(&om);
    let sse: f64 = (0..o).flat_map(|b| (0..a).map(move |k| (b, k))).map(|(b, k)| cell(b, k).iter().map(|v| (v - cm[b][k]).powi(2)).sum::<f64>()).sum();
    let sso = fa * fr * om.iter().map(|m| (m - g).powi(2)).sum::<f64>();
    let dfe = fo * fa * (fr - 1.0);
    let total: f64 = (0..o).flat_map(|b| (0..a).map(move |k| (b, k))).map(|(b, k)| cell(b, k).iter().map(|v| (v - g).powi(2)).sum::<f64>()).sum();
    if !(sse > 0.0) {
        return Err(StatError::invalid(t!("Las repeticiones son idénticas: no se puede estimar la repetibilidad.")));
    }

    let mut anova = ResultTable::new("anova", t!("Análisis de varianza"), &[(t!("Fuente"), Nf::Auto), (t!("Suma de cuadrados"), Nf::Auto), (t!("gl"), Nf::Integer), (t!("Cuadrado medio"), Nf::Auto), ("F", Nf::Auto), ("p", Nf::PValue)]);
    let mut line = |name: &str, ss: f64, df: f64, against: Option<(f64, f64)>| -> Option<f64> {
        let ms = ss / df;
        let test = against.map(|(m, d)| (ms / m, f_sf(ms / m, df, d)));
        anova.push(vec![name.into(), ss.into(), df.into(), ms.into(), test.map(|t| t.0).into(), test.map(|t| t.1).into()]);
        test.map(|t| t.1)
    };
    let (repeat, op_var, inter, part_var, op_p, inter_p);
    if p.nested {
        let ssp = fr * cm.iter().zip(&om).flat_map(|(c, m)| c.iter().map(move |x| (x - m).powi(2))).sum::<f64>();
        let dfp = fo * (fa - 1.0);
        let (mse, msp) = (sse / dfe, ssp / dfp);
        op_p = line(&p.operator, sso, fo - 1.0, Some((msp, dfp)));
        line(&tf!("{} en {}", p.part, p.operator), ssp, dfp, Some((mse, dfe)));
        line(t!("Repetibilidad"), sse, dfe, None);
        repeat = mse;
        op_var = ((sso / (fo - 1.0) - msp) / (fa * fr)).max(0.0);
        part_var = ((msp - mse) / fr).max(0.0);
        (inter, inter_p) = (None, None);
    } else {
        let ssp = fo * fr * pm.iter().map(|m| (m - g).powi(2)).sum::<f64>();
        let ssi = (fr * (0..o).map(|b| (0..a).map(|k| (cm[b][k] - om[b] - pm[k] + g).powi(2)).sum::<f64>()).sum::<f64>()).max(0.0);
        let dfi = (fo - 1.0) * (fa - 1.0);
        let pi = f_sf(ssi / dfi / (sse / dfe), dfi, dfe);
        let keep = pi <= p.pool;
        // Error against which the main effects are compared.
        let (mse, dfm) = if keep { (sse / dfe, dfe) } else { ((sse + ssi) / (dfe + dfi), dfe + dfi) };
        let base = if keep { (ssi / dfi, dfi) } else { (mse, dfm) };
        line(&p.part, ssp, fa - 1.0, Some(base));
        op_p = line(&p.operator, sso, fo - 1.0, Some(base));
        if keep {
            line(&format!("{} × {}", p.part, p.operator), ssi, dfi, Some((mse, dfe)));
        }
        line(t!("Repetibilidad"), mse * dfm, dfm, None);
        repeat = mse;
        inter = keep.then(|| ((base.0 - mse) / fr).max(0.0));
        op_var = ((sso / (fo - 1.0) - base.0) / (fa * fr)).max(0.0);
        part_var = ((ssp / (fa - 1.0) - base.0) / (fo * fr)).max(0.0);
        inter_p = Some(pi);
    }
    line(t!("Total"), total, fo * fa * fr - 1.0, None);

    let reproduce = op_var + inter.unwrap_or(0.0);
    let grr = repeat + reproduce;
    let all = grr + part_var;
    let share = |v: f64| (v / all).sqrt();
    let mut rows = vec![(t!("R&R total").to_string(), grr), (format!("  {}", t!("Repetibilidad")), repeat), (format!("  {}", t!("Reproducibilidad")), reproduce)];
    if let Some(i) = inter {
        rows.push((format!("    {}", p.operator), op_var));
        rows.push((format!("    {} × {}", p.part, p.operator), i));
    }
    rows.push((t!("Entre piezas").into(), part_var));
    rows.push((t!("Variación total").into(), all));
    let mut comp = ResultTable::new("components", t!("Componentes de la variación"), &[(t!("Origen"), Nf::Auto), (t!("Varianza"), Nf::Auto), (t!("% contribución"), Nf::Percent), (t!("Desviación típica"), Nf::Auto), (t!("% variación del estudio"), Nf::Percent), (t!("% tolerancia"), Nf::Percent)]);
    for (name, v) in &rows {
        comp.push(vec![name.as_str().into(), (*v).into(), (v / all).into(), v.sqrt().into(), share(*v).into(), p.tolerance.map(|t| p.multiple * v.sqrt() / t).into()]);
    }
    // Truncated, as usual, and never less than one category.
    let ndc = (2f64.sqrt() * (part_var / grr).sqrt()).floor().max(1.0);
    let worst = p.tolerance.map_or(share(grr), |t| share(grr).max(p.multiple * grr.sqrt() / t));
    let tone = |x: f64| if x < 0.1 { Status::Ok } else if x <= 0.3 { Status::Warn } else { Status::Violated };

    let mut out = AnalysisResult::new(Module::Stats, tf!("Estudio R&R · {}", p.measure));
    out.subtitle = tf!("{} piezas, {} operadores y {} medidas", if p.nested { a * o } else { a }, o, r);
    out.metrics = vec![Metric::new("grr", t!("% R&R del estudio"), share(grr)).format(Nf::Percent).tone(tone(share(grr)))];
    if let Some(t) = p.tolerance {
        let x = p.multiple * grr.sqrt() / t;
        out.metrics.push(Metric::new("grr_tolerance", t!("% R&R de la tolerancia"), x).format(Nf::Percent).tone(tone(x)));
    }
    out.metrics.extend([
        Metric::new("ndc", t!("Categorías distintas"), ndc).format(Nf::Integer).tone(if ndc >= 5.0 { Status::Ok } else { Status::Warn }),
        Metric::new("repeatability", t!("Repetibilidad"), share(repeat)).format(Nf::Percent),
        Metric::new("reproducibility", t!("Reproducibilidad"), share(reproduce)).format(Nf::Percent),
        Metric::new("sigma_grr", t!("Desv. típica R&R"), grr.sqrt()),
    ]);
    out.interpretation.push(if worst < 0.1 { tf!("El sistema de medida es adecuado: consume el {} de la variación.", pct(worst, 1)) } else if worst <= 0.3 { tf!("El sistema de medida consume el {} de la variación: puede aceptarse según la aplicación y el coste de mejorarlo.", pct(worst, 1)) } else { tf!("El sistema de medida no es adecuado: consume el {} de la variación.", pct(worst, 1)) });
    out.interpretation.push(if repeat >= reproduce { t!("Domina la repetibilidad: el instrumento o la forma de sujetar la pieza.").to_string() } else { t!("Domina la reproducibilidad: los operadores miden de forma distinta; revisa el procedimiento y la formación.").to_string() });
    out.interpretation.push(if ndc >= 5.0 { tf!("Distingue {} categorías de piezas, suficientes para controlar el proceso.", num(ndc, 0)) } else { tf!("Categorías de piezas que distingue: {}. Se recomiendan al menos 5.", num(ndc, 0)) });
    if let Some(pi) = inter_p {
        out.interpretation.push(if inter.is_some() { tf!("La interacción entre pieza y operador se conserva ({}).", p_value(pi)) } else { tf!("La interacción entre pieza y operador no es relevante ({}) y se ha unido a la repetibilidad.", p_value(pi)) });
    }

    let source: Vec<String> = [t!("R&R total"), t!("Repetibilidad"), t!("Reproducibilidad"), t!("Entre piezas")].iter().map(|s| s.to_string()).collect();
    let values = [grr, repeat, reproduce, part_var];
    let mut series = vec![BarSeries::new(t!("Contribución"), values.iter().map(|v| 100.0 * v / all).collect()), BarSeries::new(t!("Variación del estudio"), values.iter().map(|v| 100.0 * share(*v)).collect())];
    if let Some(t) = p.tolerance {
        series.push(BarSeries::new(t!("Tolerancia"), values.iter().map(|v| 100.0 * p.multiple * v.sqrt() / t).collect()));
    }
    out.charts.push(Chart::new("components", t!("Componentes de la variación"), ChartData::Bar { categories: source, series, horizontal: false, stacked: false, markers: vec![], lines: vec![] }).labels("", "%"));
    if !p.nested {
        let lines = (0..o).map(|b| MeanSeries { name: ops.levels[b].clone(), mean: cm[b].clone(), low: vec![f64::NAN; a], high: vec![f64::NAN; a] }).collect();
        out.charts.push(Chart::new("interaction", tf!("Medias de cada pieza por {}", p.operator), ChartData::Means { categories: parts.levels.clone(), series: lines, legend: p.operator.clone() }).labels(&p.part, &p.measure));
    }
    let boxes = (0..o).map(|b| crate::descriptive::box_group(&ops.levels[b], &(0..a).flat_map(|k| cell(b, k).clone()).collect::<Vec<_>>())).collect();
    out.charts.push(Chart::new("operators", tf!("Medidas por {}", p.operator), ChartData::Box { groups: boxes }).labels(&p.operator, &p.measure));

    // Ranges by operator: a point outside means inconsistent repetitions.
    let ranges: Vec<Vec<f64>> = (0..o).map(|b| (0..a).map(|k| super::spread_of(cell(b, k))).collect()).collect();
    let rbar = mean(&ranges.concat());
    let (d2, d3) = range_constants(r);
    let (low, high) = ((1.0 - 3.0 * d3 / d2).max(0.0) * rbar, (1.0 + 3.0 * d3 / d2) * rbar);
    let xs = [1.0, (o * a) as f64];
    let at = |b: usize| (0..a).map(|k| (b * a + k + 1) as f64).collect::<Vec<_>>();
    let labels = |b: usize| (0..a).map(|k| format!("{} · {}", ops.levels[b], parts.levels[shown[b][k]])).collect::<Vec<_>>();
    let points = (0..o).map(|b| PointSet::new(&ops.levels[b], &at(b), &ranges[b]).labelled(labels(b))).collect();
    let lines = vec![LineSeries::new(t!("Centro"), &xs, &[rbar; 2]).dashed(), LineSeries::new(t!("Límite superior"), &xs, &[high; 2]).dashed(), LineSeries::new(t!("Límite inferior"), &xs, &[low; 2]).dashed()];
    out.charts.push(Chart::new("ranges", t!("Recorridos de las repeticiones"), ChartData::Scatter { points, lines, bands: vec![], markers: vec![], vectors: vec![] }).labels(t!("Pieza dentro de cada operador"), t!("Recorrido")).section(stataxis_core::Section::Diagnostics));

    let wild = ranges.iter().flatten().filter(|x| **x > high).count();
    out.assumptions.push(if wild == 0 { note("ranges", t!("Repeticiones consistentes"), Status::Ok, t!("Ningún recorrido sale de su límite.").into()) } else { note("ranges", t!("Repeticiones consistentes"), Status::Violated, tf!("Recorridos por encima del límite de {}: {}. Revisa esas medidas y repítelas.", stataxis_core::format::auto(high), wild)) });
    let resolved = cm.iter().flatten().filter(|m| (*m - g).abs() > 3.0 * (rbar / d2) / fr.sqrt()).count();
    let half = 2 * resolved >= o * a;
    out.assumptions.push(note("resolution", t!("Piezas representativas"), if half { Status::Ok } else { Status::Warn }, if half { tf!("{} de {} medias se distinguen del error de medida.", resolved, o * a) } else { tf!("Solo {} de {} medias se distinguen del error de medida: elige piezas que cubran toda la variación del proceso.", resolved, o * a) }));
    if let Some(op) = op_p {
        out.assumptions.push(if op > 0.05 { note("operators", t!("Operadores equivalentes"), Status::Ok, tf!("No se aprecian diferencias entre operadores ({}).", p_value(op))) } else { note("operators", t!("Operadores equivalentes"), Status::Warn, tf!("Hay diferencias sistemáticas entre operadores ({}).", p_value(op))) });
    }
    if a * o < 15 {
        out.assumptions.push(note("size", t!("Tamaño del estudio"), Status::Warn, tf!("Hay {} combinaciones de pieza y operador; se recomiendan al menos 15.", a * o)));
    }
    let mut by = ResultTable::new("operators", t!("Resumen por operador"), &[(p.operator.as_str(), Nf::Auto), (t!("Media"), Nf::Auto), (t!("Desviación típica"), Nf::Auto), (t!("Recorrido medio"), Nf::Auto)]);
    for b in 0..o {
        let v: Vec<f64> = (0..a).flat_map(|k| cell(b, k).clone()).collect();
        by.push(vec![Cell::from(ops.levels[b].as_str()), om[b].into(), std_dev(&v).into(), mean(&ranges[b]).into()]);
    }
    out.tables = vec![comp, anova, by];
    Ok(out)
}
