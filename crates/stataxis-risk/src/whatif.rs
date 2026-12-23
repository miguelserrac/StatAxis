//! What-if analysis over a model of values and equations: goal seek and
//! sensitivity tables of one and two variables.

use crate::model::{graph, CompiledModel, Equation};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{auto, num};
use stataxis_core::{t, tf};
use stataxis_core::{AnalysisResult, AssumptionCheck, Cell, Chart, ChartData, LineSeries, Marker, Metric, Module, NumberFormat as Nf, Result, ResultTable, StatError, Status};

/// Dato del modelo con su valor actual.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Value {
    /// Nombre usado en las ecuaciones.
    pub name: String,
    pub value: f64,
}

/// Busca el valor de un dato con el que un resultado alcanza un objetivo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GoalParams {
    pub inputs: Vec<Value>,
    pub equations: Vec<Equation>,
    /// Ecuación que debe alcanzar el objetivo.
    pub output: String,
    pub goal: f64,
    /// Dato que se cambia para conseguirlo.
    pub change: String,
    /// Límites del dato, si los tiene.
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
}

/// Valores que recorre un dato.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Sweep {
    pub name: String,
    pub from: f64,
    pub to: f64,
    /// Número de valores, con los extremos incluidos.
    pub points: usize,
}

/// Tabla de sensibilidad de una variable, o de dos si se indica `column`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SensitivityParams {
    pub inputs: Vec<Value>,
    pub equations: Vec<Equation>,
    /// Ecuaciones que se tabulan.
    pub outputs: Vec<String>,
    pub row: Sweep,
    #[serde(default)]
    pub column: Option<Sweep>,
}

struct Model {
    graph: CompiledModel,
    base: Vec<f64>,
}

impl Model {
    fn new(inputs: &[Value], equations: &[Equation], outputs: &[String]) -> Result<Self> {
        if let Some(i) = inputs.iter().find(|i| !i.value.is_finite()) {
            return Err(StatError::invalid(tf!("El dato «{}» necesita un valor.", i.name)));
        }
        let names: Vec<&str> = inputs.iter().map(|i| i.name.as_str()).collect();
        Ok(Self { graph: graph(&names, equations, outputs)?, base: inputs.iter().map(|i| i.value).collect() })
    }
    fn input(&self, name: &str) -> Result<usize> {
        self.graph.names[..self.base.len()].iter().position(|n| n == name.trim()).ok_or_else(|| StatError::invalid(tf!("«{}» no es un dato del modelo.", name)))
    }
    fn slot(&self, name: &str) -> Result<usize> {
        self.graph.names.iter().position(|n| n == name.trim()).ok_or_else(|| StatError::invalid(tf!("La salida «{}» no corresponde a ninguna ecuación.", name)))
    }
    /// Every variable of the model with some of the inputs changed.
    fn at(&self, changes: &[(usize, f64)]) -> Vec<f64> {
        let mut x = self.base.clone();
        changes.iter().for_each(|(i, v)| x[*i] = *v);
        self.graph.evaluate(&x)
    }
}

/// Bisection with secant steps inside a bracket with a change of sign.
fn refine(f: &dyn Fn(f64) -> f64, (mut a, mut b): (f64, f64)) -> f64 {
    let (mut fa, mut fb) = (f(a), f(b));
    for i in 0..300 {
        if fa == 0.0 {
            return a;
        }
        if fb == 0.0 || (b - a).abs() <= f64::EPSILON * a.abs().max(b.abs()) {
            return b;
        }
        let secant = b - fb * (b - a) / (fb - fa);
        let inside = secant > a.min(b) && secant < a.max(b);
        // Alternating both guarantees that the bracket keeps shrinking.
        let m = if i % 2 == 0 && inside { secant } else { a + (b - a) / 2.0 };
        let fm = f(m);
        if fm.is_nan() {
            break;
        }
        if (fm < 0.0) == (fa < 0.0) {
            (a, fa) = (m, fm);
        } else {
            (b, fb) = (m, fm);
        }
    }
    if fa.abs() < fb.abs() { a } else { b }
}

/// Closest point to zero of `|f|` inside an interval, by golden section.
fn closest(f: &dyn Fn(f64) -> f64, (mut a, mut b): (f64, f64)) -> f64 {
    let g = (5f64.sqrt() - 1.0) / 2.0;
    for _ in 0..200 {
        let (c, d) = (b - g * (b - a), a + g * (b - a));
        if f(c).abs() < f(d).abs() { b = d } else { a = c }
    }
    (a + b) / 2.0
}

/// Points where the function is looked at: the whole interval when it has two
/// limits, or wider and wider steps around the current value.
fn mesh(x0: f64, min: Option<f64>, max: Option<f64>) -> Vec<f64> {
    if let (Some(a), Some(b)) = (min, max) {
        return (0..=2_000).map(|i| a + (b - a) * f64::from(i) / 2_000.0).collect();
    }
    let scale = if x0 == 0.0 { 1.0 } else { x0.abs() };
    let start = x0.clamp(min.unwrap_or(f64::NEG_INFINITY), max.unwrap_or(f64::INFINITY));
    let steps: Vec<f64> = (0..=1_200).map(|i| scale * 10f64.powf(-4.0 + f64::from(i) / 100.0)).collect();
    let mut v: Vec<f64> = steps.iter().map(|s| start - s).chain([start]).chain(steps.iter().map(|s| start + s)).filter(|v| min.is_none_or(|m| *v >= m) && max.is_none_or(|m| *v <= m)).collect();
    v.extend(min);
    v.extend(max);
    v.sort_by(f64::total_cmp);
    v.dedup();
    v
}

pub fn goal_seek(p: &GoalParams) -> Result<AnalysisResult> {
    let m = Model::new(&p.inputs, &p.equations, std::slice::from_ref(&p.output))?;
    let (x, y) = (m.input(&p.change)?, m.slot(&p.output)?);
    if y < m.base.len() {
        return Err(StatError::invalid(t!("Elige como resultado una ecuación del modelo, no un dato.")));
    }
    if !p.goal.is_finite() || matches!((p.min, p.max), (Some(a), Some(b)) if a >= b) {
        return Err(StatError::invalid(t!("Revisa el objetivo y los límites: el mínimo debe ser menor que el máximo.")));
    }
    let now = m.base[x];
    let f = |v: f64| m.at(&[(x, v)])[y] - p.goal;
    let points = mesh(now, p.min, p.max);
    let values: Vec<f64> = points.iter().map(|v| f(*v)).collect();
    let tolerance = |a: f64, b: f64| 1e-7 * p.goal.abs().max(1e-6 * a.abs().min(b.abs())).max(1e-9);
    let mut found: Vec<f64> = Vec::new();
    for i in 0..points.len() {
        if values[i] == 0.0 {
            found.push(points[i]);
        } else if i > 0 && values[i - 1] * values[i] < 0.0 {
            let r = refine(&f, (points[i - 1], points[i]));
            // A jump also changes the sign, but it does not reach the goal.
            if f(r).abs() <= tolerance(values[i - 1], values[i]) {
                found.push(r);
            }
        }
    }
    // The curve may touch the goal without crossing it.
    let near = (0..points.len()).filter(|i| values[*i].is_finite()).min_by(|a, b| values[*a].abs().total_cmp(&values[*b].abs()));
    let Some(near) = near else {
        return Err(StatError::invalid(tf!("«{}» no se puede calcular con ningún valor de «{}» en esos límites.", p.output, p.change)));
    };
    let best = closest(&f, (points[near.saturating_sub(1)], points[(near + 1).min(points.len() - 1)]));
    let best = if f(best).abs() <= values[near].abs() { best } else { points[near] };
    if found.is_empty() && f(best).abs() <= tolerance(p.goal, 0.0) {
        found.push(best);
    }
    found.sort_by(|a, b| (a - now).abs().total_cmp(&(b - now).abs()));
    found.dedup_by(|a, b| (*a - *b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1e-9));
    let solved = !found.is_empty();
    let solution = found.first().copied().unwrap_or(best);
    let (before, after) = (m.at(&[]), m.at(&[(x, solution)]));

    let mut r = AnalysisResult::new(Module::Risk, tf!("Buscar objetivo: {} = {}", p.output, auto(p.goal)));
    r.subtitle = tf!("Cambiando {}", p.change);
    r.metrics.push(Metric::new("solution", &p.change, solution).tone(if solved { Status::Ok } else { Status::Violated }));
    r.metrics.push(Metric::new("reached", &p.output, after[y]));
    r.metrics.push(Metric::new("before", &tf!("{} actual", p.change), now));
    r.metrics.push(Metric::new("output_before", &tf!("{} actual", p.output), before[y]));
    if now != 0.0 {
        r.metrics.push(Metric::new("change", t!("Cambio necesario"), (solution - now) / now.abs()).format(Nf::Percent));
    }
    r.interpretation.push(if solved {
        tf!("Para que «{}» valga {}, «{}» debe pasar de {} a {}.", p.output, auto(p.goal), p.change, auto(now), auto(solution))
    } else {
        tf!("Ningún valor de «{}» en los límites consigue que «{}» valga {}. Lo más cercano es {} con {} = {}.", p.change, p.output, auto(p.goal), auto(after[y]), p.change, auto(solution))
    });
    if found.len() > 1 {
        r.interpretation.push(tf!("Hay {} valores que alcanzan el objetivo; se muestra el más cercano al actual. Fija límites para elegir otro.", found.len()));
        let mut t = ResultTable::new("solutions", t!("Valores que alcanzan el objetivo"), &[(p.change.as_str(), Nf::Auto), (p.output.as_str(), Nf::Auto)]);
        found.iter().take(50).for_each(|v| t.push(vec![(*v).into(), m.at(&[(x, *v)])[y].into()]));
        r.tables.push(t);
    }
    r.assumptions.push(AssumptionCheck {
        key: "reached".into(),
        name: t!("Objetivo alcanzado").into(),
        status: if solved { Status::Ok } else { Status::Violated },
        statistic: None,
        p_value: None,
        explanation: tf!("Diferencia con el objetivo: {}.", auto(after[y] - p.goal)),
        action: None,
    });
    let mut t = ResultTable::new("model", t!("Modelo antes y después"), &[(t!("Variable"), Nf::Auto), (t!("Actual"), Nf::Auto), (t!("Con el objetivo"), Nf::Auto), (t!("Cambio"), Nf::Auto), (t!("Cambio %"), Nf::Percent)]);
    for (i, n) in m.graph.names.iter().enumerate() {
        let d = after[i] - before[i];
        t.push(vec![n.as_str().into(), before[i].into(), after[i].into(), d.into(), if before[i] == 0.0 { Cell::Null } else { (d / before[i].abs()).into() }]);
    }
    r.tables.push(t);
    let span = (solution - now).abs().max(solution.abs() * 0.1).max(1e-6) * 0.6;
    let lo = p.min.unwrap_or(f64::NEG_INFINITY).max(solution.min(now) - span);
    let hi = p.max.unwrap_or(f64::INFINITY).min(solution.max(now) + span);
    let xs: Vec<f64> = (0..=200).map(|i| lo + (hi - lo) * f64::from(i) / 200.0).collect();
    let ys: Vec<f64> = xs.iter().map(|v| f(*v) + p.goal).collect();
    let markers = vec![Marker::y(p.goal, t!("Objetivo")), Marker::x(solution, t!("Solución")), Marker::x(now, t!("Actual"))];
    let data = ChartData::Line { series: vec![LineSeries::new(&p.output, &xs, &ys)], bands: vec![], points: vec![], markers, x_axis: Default::default() };
    r.charts.push(Chart::new("curve", tf!("{} según {}", p.output, p.change), data).labels(&p.change, &p.output));
    r.payload = json!({ "input": p.change, "solution": solution, "solved": solved });
    Ok(r)
}

fn sweep(m: &Model, s: &Sweep, most: usize) -> Result<(usize, Vec<f64>)> {
    let i = m.input(&s.name)?;
    if !(s.from.is_finite() && s.to.is_finite()) || s.from == s.to || !(2..=most).contains(&s.points) {
        return Err(StatError::invalid(tf!("Indica un inicio y un final distintos y entre 2 y {} valores para «{}».", most, s.name)));
    }
    let last = (s.points - 1) as f64;
    // Rounding removes the noise of the division: 0,3 instead of 0,30000000000000004.
    Ok((i, (0..s.points).map(|k| stataxis_core::format::clean(s.from + (s.to - s.from) * k as f64 / last)).collect()))
}

pub fn sensitivity(p: &SensitivityParams) -> Result<AnalysisResult> {
    if p.outputs.is_empty() {
        return Err(StatError::invalid(t!("Elige al menos un resultado.")));
    }
    let m = Model::new(&p.inputs, &p.equations, &p.outputs)?;
    let slots: Vec<usize> = p.outputs.iter().map(|o| m.slot(o)).collect::<Result<_>>()?;
    let base = m.at(&[]);
    let mut r = AnalysisResult::new(Module::Risk, t!("Tabla de sensibilidad"));
    for (o, s) in p.outputs.iter().zip(&slots) {
        r.metrics.push(Metric::new(&format!("base:{o}"), &tf!("{} actual", o), base[*s]));
    }
    match &p.column {
        None => one(p, &m, &slots, &base, &mut r)?,
        Some(c) => two(p, c, &m, &slots, &mut r)?,
    }
    Ok(r)
}

fn one(p: &SensitivityParams, m: &Model, slots: &[usize], base: &[f64], r: &mut AnalysisResult) -> Result<()> {
    let (i, xs) = sweep(m, &p.row, 500)?;
    r.subtitle = tf!("{} de {} a {}", p.row.name, auto(p.row.from), auto(p.row.to));
    let runs: Vec<Vec<f64>> = xs.iter().map(|x| m.at(&[(i, *x)])).collect();
    let mut heads = vec![(p.row.name.clone(), Nf::Auto)];
    for o in &p.outputs {
        heads.push((o.clone(), Nf::Auto));
        heads.push((tf!("{}: cambio %", o), Nf::Percent));
    }
    let heads: Vec<(&str, Nf)> = heads.iter().map(|(n, f)| (n.as_str(), *f)).collect();
    let mut t = ResultTable::new("sensitivity", t!("Sensibilidad de una variable"), &heads);
    for (x, run) in xs.iter().zip(&runs) {
        let mut row: Vec<Cell> = vec![(*x).into()];
        for s in slots {
            row.push(run[*s].into());
            row.push(if base[*s] == 0.0 { Cell::Null } else { ((run[*s] - base[*s]) / base[*s].abs()).into() });
        }
        t.push(row);
    }
    r.tables.push(t);
    for (k, (o, s)) in p.outputs.iter().zip(slots).enumerate() {
        let ys: Vec<f64> = runs.iter().map(|v| v[*s]).collect();
        let finite = || ys.iter().zip(&xs).filter(|(y, _)| y.is_finite());
        if let (Some(lo), Some(hi)) = (finite().min_by(|a, b| a.0.total_cmp(b.0)), finite().max_by(|a, b| a.0.total_cmp(b.0))) {
            r.interpretation.push(tf!("«{}» va de {} (con {} = {}) a {} (con {} = {}).", o, auto(*lo.0), p.row.name, auto(*lo.1), auto(*hi.0), p.row.name, auto(*hi.1)));
        }
        let b = m.base[i];
        let h = (b.abs() * 1e-4).max(1e-6);
        let slope = (m.at(&[(i, b + h)])[*s] - m.at(&[(i, b - h)])[*s]) / (2.0 * h);
        if base[*s] != 0.0 && b != 0.0 && slope.is_finite() {
            r.interpretation.push(tf!("Un 1 % más de «{}» sobre su valor actual cambia «{}» un {} %.", p.row.name, o, num(slope * b / base[*s] * if base[*s] < 0.0 { -1.0 } else { 1.0 }, 2)));
        }
        let mut markers = vec![Marker::x(b, t!("Actual"))];
        if ys.iter().any(|y| *y > 0.0) && ys.iter().any(|y| *y < 0.0) {
            markers.push(Marker::y(0.0, "0"));
        }
        let data = ChartData::Line { series: vec![LineSeries::new(o, &xs, &ys)], bands: vec![], points: vec![], markers, x_axis: Default::default() };
        r.charts.push(Chart::new(&format!("curve:{k}"), tf!("{} según {}", o, p.row.name), data).labels(&p.row.name, o));
    }
    Ok(())
}

fn two(p: &SensitivityParams, c: &Sweep, m: &Model, slots: &[usize], r: &mut AnalysisResult) -> Result<()> {
    let ((i, xs), (j, ys)) = (sweep(m, &p.row, 60)?, sweep(m, c, 60)?);
    if i == j {
        return Err(StatError::invalid(t!("Elige dos datos distintos para las filas y las columnas.")));
    }
    r.subtitle = tf!("{} en filas y {} en columnas", p.row.name, c.name);
    let runs: Vec<Vec<Vec<f64>>> = xs.iter().map(|x| ys.iter().map(|y| m.at(&[(i, *x), (j, *y)])).collect()).collect();
    let (left, top): (Vec<String>, Vec<String>) = (xs.iter().map(|x| auto(*x)).collect(), ys.iter().map(|y| auto(*y)).collect());
    for (k, (o, s)) in p.outputs.iter().zip(slots).enumerate() {
        let grid: Vec<Vec<f64>> = runs.iter().map(|row| row.iter().map(|v| v[*s]).collect()).collect();
        let corner = format!("{} \\ {}", p.row.name, c.name);
        let heads: Vec<(&str, Nf)> = std::iter::once((corner.as_str(), Nf::Auto)).chain(top.iter().map(|t| (t.as_str(), Nf::Auto))).collect();
        let mut t = ResultTable::new(&format!("grid:{k}"), &tf!("{} según {} y {}", o, p.row.name, c.name), &heads);
        for (x, row) in xs.iter().zip(&grid) {
            t.push(std::iter::once(Cell::from(*x)).chain(row.iter().map(|v| Cell::from(*v))).collect());
        }
        r.tables.push(t);
        let all = || grid.iter().flatten().copied().filter(|v| v.is_finite());
        let (min, max) = (all().fold(f64::INFINITY, f64::min), all().fold(f64::NEG_INFINITY, f64::max));
        if min > max {
            continue;
        }
        let place = |v: f64| grid.iter().enumerate().find_map(|(a, row)| row.iter().position(|x| *x == v).map(|b| (a, b))).unwrap_or((0, 0));
        let ((a, b), (d, e)) = (place(min), place(max));
        r.interpretation.push(tf!("«{}» va de {} ({} = {}, {} = {}) a {} ({} = {}, {} = {}).", o, auto(min), p.row.name, left[a], c.name, top[b], auto(max), p.row.name, left[d], c.name, top[e]));
        if min < 0.0 && max > 0.0 {
            let positive = all().filter(|v| *v > 0.0).count();
            r.interpretation.push(tf!("Es positivo en {} de las {} combinaciones.", positive, all().count()));
        }
        let data = ChartData::Heatmap { x: top.clone(), y: left.clone(), values: grid, min, max };
        r.charts.push(Chart::new(&format!("map:{k}"), tf!("{} según {} y {}", o, p.row.name, c.name), data).labels(&c.name, &p.row.name));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(name: &str, value: f64) -> Value {
        Value { name: name.into(), value }
    }
    fn equation(name: &str, expression: &str) -> Equation {
        Equation { name: name.into(), expression: expression.into() }
    }
    fn seek(expression: &str, now: f64, goal: f64, min: Option<f64>, max: Option<f64>) -> AnalysisResult {
        goal_seek(&GoalParams { inputs: vec![value("x", now)], equations: vec![equation("y", expression)], output: "y".into(), goal, change: "x".into(), min, max }).unwrap()
    }

    #[test]
    fn goals_are_reached() {
        let at = |r: &AnalysisResult| r.metric("solution").unwrap();
        // Break-even: (25 - 14)·q = 33000 → q = 3000.
        assert!((at(&seek("(25 - 14) * x - 33000", 1000.0, 0.0, None, None)) - 3000.0).abs() < 1e-6);
        // Price that doubles the money in 10 years: 2^(1/10) - 1.
        assert!((at(&seek("100 * (1 + x)^10", 0.03, 200.0, None, None)) - 0.071_773_462_536_293).abs() < 1e-9);
        // The nearest of two roots, and the other one inside its limits.
        let r = seek("x^2", 1.0, 9.0, None, None);
        assert!((at(&r) - 3.0).abs() < 1e-9 && r.tables[0].rows.len() == 2);
        assert!((at(&seek("x^2", 1.0, 9.0, Some(-10.0), Some(0.0))) + 3.0).abs() < 1e-9);
        // It touches the goal without crossing it.
        assert!((at(&seek("(x - 2)^2", 1.0, 0.0, None, None)) - 2.0).abs() < 1e-4);
    }

    #[test]
    fn unreachable_goals_and_jumps_are_reported() {
        let r = seek("x^2 + 1", 3.0, 0.0, None, None);
        assert_eq!(r.assumptions[0].status, Status::Violated);
        assert!(r.metric("solution").unwrap().abs() < 1e-3 && (r.metric("reached").unwrap() - 1.0).abs() < 1e-6);
        // 1/x changes its sign at a pole.
        assert_eq!(seek("1 / x", 1.0, 0.0, Some(-1.0), Some(1.0)).assumptions[0].status, Status::Violated);
    }

    #[test]
    fn tables_of_one_and_two_variables() {
        let sweep = |name: &str, from: f64, to: f64, points: usize| Sweep { name: name.into(), from, to, points };
        let mut p = SensitivityParams {
            inputs: vec![value("precio", 10.0), value("unidades", 100.0)],
            equations: vec![equation("ingresos", "precio * unidades"), equation("beneficio", "ingresos - 600")],
            outputs: vec!["beneficio".into()],
            row: sweep("precio", 5.0, 15.0, 11),
            column: None,
        };
        let r = sensitivity(&p).unwrap();
        assert_eq!(r.tables[0].rows.len(), 11);
        assert_eq!((r.tables[0].rows[0][1].as_f64(), r.tables[0].rows[10][2].as_f64()), (Some(-100.0), Some(1.25)));
        p.column = Some(sweep("unidades", 80.0, 120.0, 5));
        let r = sensitivity(&p).unwrap();
        // 7 × 110 - 600.
        assert_eq!((r.tables[0].rows[2][4].as_f64(), r.tables[0].columns.len()), (Some(170.0), 6));
        p.column = Some(sweep("precio", 1.0, 2.0, 3));
        assert!(sensitivity(&p).is_err());
    }
}
