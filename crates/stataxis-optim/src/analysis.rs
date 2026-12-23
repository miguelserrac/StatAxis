//! Linear and mixed-integer analysis: parameters in, displayable result out.

use stataxis_core::{t, tf};
use crate::backend::{default_backend, Limits, SolveStatus, Solved};
use crate::problem::{compile, LinearParams, Problem, Relation, Row, Sense, Variable};
use crate::sensitivity::{analyse, Sensitivity};
use serde_json::json;
use stataxis_core::format::{auto, num, pct};
use stataxis_core::{
    AnalysisResult, AssumptionCheck, BarSeries, Cell, Chart, ChartData, LineSeries, Marker, Metric, Module, NumberFormat as Nf,
    PointSet, QuickAction, Result, ResultTable, RunContext, Section, StatError, Status, Table,
};
use std::time::Duration;

pub(crate) fn check(key: &str, name: &str, status: Status, explanation: impl Into<String>) -> AssumptionCheck {
    AssumptionCheck { key: key.into(), name: name.into(), status, statistic: None, p_value: None, explanation: explanation.into(), action: None }
}

pub(crate) fn limits(p: &LinearParams) -> Result<Limits> {
    if !(p.time_limit > 0.0 && p.time_limit <= 3_600.0) {
        return Err(StatError::invalid(t!("El límite de tiempo debe estar entre 0 y 3.600 segundos.")));
    }
    if !(0.0..1.0).contains(&p.mip_gap) {
        return Err(StatError::invalid(t!("El gap debe estar entre 0 y 1.")));
    }
    Ok(Limits { time: Duration::from_secs_f64(p.time_limit), mip_gap: p.mip_gap })
}

/// Minimum relaxation of the constraints that makes the model feasible.
fn conflicts(p: &Problem, l: Limits, ctx: &RunContext) -> Result<Vec<(usize, f64)>> {
    let mut q = p.clone();
    q.sense = Sense::Minimize;
    q.variables.iter_mut().for_each(|v| v.cost = 0.0);
    let first = q.variables.len();
    for (i, r) in p.rows.iter().enumerate() {
        for sign in [1.0, -1.0] {
            q.rows[i].terms.push((q.variables.len(), sign));
            q.variables.push(Variable { name: tf!("ajuste {} {}", i, sign), integer: false, lower: 0.0, upper: f64::INFINITY, cost: 1.0 / (1.0 + r.rhs.abs()) });
        }
    }
    let s = default_backend().solve(&q, l, ctx)?;
    if s.x.is_empty() {
        return Ok(vec![]);
    }
    Ok((0..p.rows.len())
        .map(|i| (i, s.x[first + 2 * i + 1] - s.x[first + 2 * i]))
        .filter(|(i, v)| v.abs() > 1e-6 * (1.0 + p.rows[*i].rhs.abs()))
        .collect())
}

pub fn linear(p: &LinearParams, table: Option<&Table>, ctx: &RunContext) -> Result<AnalysisResult> {
    let problem = compile(p, table)?;
    let l = limits(p)?;
    let backend = default_backend();
    ctx.progress(0.05, t!("Resolviendo el modelo"));
    let s = backend.solve(&problem, l, ctx)?;
    let mut out = AnalysisResult::new(Module::Solver, if problem.is_integer() { t!("Optimización entera mixta") } else { t!("Programación lineal") });
    out.subtitle = tf!("{} · {} variables · {} restricciones", if p.sense == Sense::Maximize { t!("Maximizar") } else { t!("Minimizar") }, problem.variables.len(), problem.rows.len());
    let tone = match s.status {
        SolveStatus::Optimal => Status::Ok,
        SolveStatus::TimeLimit => Status::Warn,
        _ => Status::Violated,
    };
    out.metrics.push(Metric::new("status", t!("Estado"), s.status.label()).tone(tone));
    out.payload = json!({ "status": s.status, "backend": backend.name() });
    if s.x.is_empty() {
        no_solution(&mut out, &problem, &s, l, ctx)?;
        return Ok(out);
    }
    let objective = problem.objective(&s.x);
    let sens = s.duals.as_ref().and_then(|d| analyse(&problem, &s.x, d));
    let active: Vec<bool> = problem.rows.iter().map(|r| (r.activity(&s.x) - r.rhs).abs() <= 1e-6 * (1.0 + r.rhs.abs())).collect();
    let binding = active.iter().filter(|a| **a).count();
    out.metrics.insert(0, Metric::new("objective", t!("Valor objetivo"), objective));
    out.metrics.push(Metric::new("active", t!("Restricciones activas"), binding).format(Nf::Integer));
    if problem.is_integer() {
        out.metrics.push(Metric::new("gap", t!("Gap MIP"), s.gap).format(Nf::Percent));
    }
    out.metrics.push(Metric::new("time", t!("Tiempo (ms)"), s.elapsed.as_secs_f64() * 1_000.0));
    tables(&mut out, &problem, &s, sens.as_ref(), &active);
    charts(&mut out, &problem, &s, sens.as_ref());
    diagnostics(&mut out, p, &problem, &s, sens.as_ref());
    interpret(&mut out, &problem, &s, sens.as_ref(), objective, &active);
    out.payload = json!({
        "status": s.status,
        "backend": backend.name(),
        "objective": objective,
        "solution": problem.variables.iter().zip(&s.x).filter(|(_, x)| x.abs() > 1e-9).take(500).map(|(v, x)| (v.name.clone(), json!(x))).collect::<serde_json::Map<_, _>>(),
    });
    Ok(out)
}

fn no_solution(out: &mut AnalysisResult, p: &Problem, s: &Solved, l: Limits, ctx: &RunContext) -> Result<()> {
    match s.status {
        SolveStatus::Infeasible => {
            let c = conflicts(p, l, ctx)?;
            let mut t = ResultTable::new("conflicts", t!("Ajuste mínimo para que haya solución"), &[(t!("Restricción"), Nf::Auto), (t!("Límite actual"), Nf::Auto), (t!("Límite necesario"), Nf::Auto), (t!("Cambio"), Nf::Auto)]);
            for (i, v) in &c {
                t.push(vec![p.rows[*i].name.as_str().into(), p.rows[*i].rhs.into(), (p.rows[*i].rhs + v).into(), (*v).into()]);
            }
            out.assumptions.push(check(
                "feasible",
                t!("Factibilidad"),
                Status::Violated,
                if c.is_empty() {
                    t!("Ninguna combinación de valores cumple todas las restricciones y cotas a la vez.").to_string()
                } else {
                    tf!("Las restricciones se contradicen. Bastaría con relajar: {}.", c.iter().take(5).map(|(i, _)| p.rows[*i].name.as_str()).collect::<Vec<_>>().join(", "))
                },
            ));
            out.interpretation.push(t!("El modelo es infactible: no existe ninguna solución que respete todas las condiciones.").into());
            if !c.is_empty() {
                out.interpretation.push(t!("La tabla muestra el menor cambio de límites con el que el modelo tendría solución.").into());
                out.tables.push(t);
            }
        }
        SolveStatus::Unbounded => {
            let better = |v: &&Variable| {
                let up = (v.cost > 0.0) == (p.sense == Sense::Maximize);
                v.cost != 0.0 && if up { v.upper.is_infinite() } else { v.lower.is_infinite() }
            };
            let names: Vec<&str> = p.variables.iter().filter(better).take(6).map(|v| v.name.as_str()).collect();
            out.assumptions.push(check("bounded", t!("Acotación"), Status::Violated, tf!("El objetivo puede mejorar sin límite. Revisa las cotas de: {}.", names.join(", "))));
            out.interpretation.push(t!("El modelo no está acotado: falta alguna restricción que limite las variables que mejoran el objetivo.").into());
        }
        _ => {
            out.assumptions.push(check("time", t!("Límite de tiempo"), Status::Violated, t!("El tiempo se agotó antes de encontrar una solución factible. Aumenta el límite o simplifica el modelo.")));
            out.interpretation.push(t!("No se encontró ninguna solución en el tiempo disponible; eso no significa que no exista.").into());
        }
    }
    Ok(())
}

fn tables(out: &mut AnalysisResult, p: &Problem, s: &Solved, sens: Option<&Sensitivity>, active: &[bool]) {
    const LIMIT: usize = 2_000;
    let mut v = ResultTable::new(
        "variables",
        t!("Variables de decisión"),
        &[(t!("Variable"), Nf::Auto), (t!("Valor"), Nf::Auto), (t!("Coef. objetivo"), Nf::Auto), (t!("Contribución"), Nf::Auto), (t!("Coste reducido"), Nf::Auto), (t!("Aumento permitido"), Nf::Auto), (t!("Disminución permitida"), Nf::Auto)],
    );
    // With many variables, those that take part in the solution come first.
    let mut order: Vec<usize> = (0..p.variables.len()).collect();
    if order.len() > 200 {
        order.sort_by_key(|j| s.x[*j].abs() <= 1e-9);
    }
    for j in order.into_iter().take(LIMIT) {
        let x = &p.variables[j];
        v.push(vec![
            x.name.as_str().into(),
            s.x[j].into(),
            x.cost.into(),
            (x.cost * s.x[j]).into(),
            sens.map(|r| r.reduced_costs[j]).into(),
            sens.map_or(Cell::Null, |r| limit(r.cost_ranges[j].1)),
            sens.map_or(Cell::Null, |r| limit(r.cost_ranges[j].0)),
        ]);
    }
    out.tables.push(v);
    let mut c = ResultTable::new(
        "constraints",
        t!("Restricciones"),
        &[
            (t!("Restricción"), Nf::Auto), (t!("Valor"), Nf::Auto), (t!("Tipo"), Nf::Auto), (t!("Límite"), Nf::Auto), (t!("Holgura"), Nf::Auto), (t!("Activa"), Nf::Auto),
            (t!("Precio sombra"), Nf::Auto), (t!("Aumento permitido"), Nf::Auto), (t!("Disminución permitida"), Nf::Auto),
        ],
    );
    for (i, r) in p.rows.iter().enumerate().take(LIMIT) {
        let a = r.activity(&s.x);
        let slack = match r.relation {
            Relation::Le => r.rhs - a,
            Relation::Ge => a - r.rhs,
            Relation::Eq => 0.0,
        };
        let price = sens.map(|r| r.shadow_prices[i]).or_else(|| s.duals.as_ref().map(|d| d[i]));
        c.push(vec![
            r.name.as_str().into(),
            a.into(),
            r.relation.symbol().into(),
            r.rhs.into(),
            (if slack.abs() < 1e-9 * (1.0 + r.rhs.abs()) { 0.0 } else { slack }).into(),
            active[i].into(),
            price.into(),
            sens.map_or(Cell::Null, |r| limit(r.rhs_ranges[i].1)),
            sens.map_or(Cell::Null, |r| limit(r.rhs_ranges[i].0)),
        ]);
    }
    out.tables.push(c);
}

fn limit(v: f64) -> Cell {
    if v.is_infinite() {
        t!("Sin límite").into()
    } else {
        v.into()
    }
}

fn bars(id: &str, title: &str, series: &str, items: Vec<(String, f64)>, markers: Vec<Marker>) -> Chart {
    let (categories, values) = items.into_iter().unzip();
    Chart::new(id, title, ChartData::Bar { categories, series: vec![BarSeries { name: series.into(), values, ..Default::default() }], horizontal: true, stacked: false, markers, lines: vec![] })
}

fn charts(out: &mut AnalysisResult, p: &Problem, s: &Solved, sens: Option<&Sensitivity>) {
    if p.variables.len() == 2 && !p.rows.is_empty() {
        out.charts.push(region(p, &s.x));
    }
    let mut used: Vec<(String, f64)> = p.variables.iter().zip(&s.x).filter(|(_, x)| x.abs() > 1e-9).map(|(v, x)| (v.name.clone(), *x)).collect();
    if used.len() > 30 {
        used.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
        used.truncate(30);
    }
    if !used.is_empty() {
        out.charts.push(bars("solution", t!("Solución (variables distintas de cero)"), t!("Valor"), used, vec![]));
    }
    let mut usage: Vec<(String, f64)> = p.rows.iter().filter(|r| r.rhs > 0.0 && r.relation == Relation::Le).map(|r| (r.name.clone(), r.activity(&s.x) / r.rhs)).collect();
    if !usage.is_empty() {
        usage.sort_by(|a, b| b.1.total_cmp(&a.1));
        usage.truncate(30);
        out.charts.push(bars("usage", t!("Uso de los recursos (1 = agotado)"), t!("Uso"), usage, vec![Marker::x(1.0, t!("Límite"))]));
    }
    if let Some(r) = sens {
        let mut prices: Vec<(String, f64)> = p.rows.iter().zip(&r.shadow_prices).filter(|(_, y)| y.abs() > 1e-9).map(|(r, y)| (r.name.clone(), *y)).collect();
        if !prices.is_empty() {
            prices.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
            prices.truncate(30);
            out.charts.push(bars("shadow", t!("Precios sombra"), t!("Cambio del objetivo por unidad"), prices, vec![]).section(Section::Diagnostics));
        }
    }
}

/// Feasible region of a two-variable model with its optimum.
fn region(p: &Problem, x: &[f64]) -> Chart {
    // Window large enough for the optimum and the axis intercepts.
    let mut top = [x[0].abs() * 1.5 + 1.0, x[1].abs() * 1.5 + 1.0];
    for r in &p.rows {
        let mut a = [0.0; 2];
        r.terms.iter().for_each(|(j, v)| a[*j] += v);
        for k in 0..2 {
            let cross = r.rhs / a[k];
            if cross.is_finite() && cross > 0.0 && cross < 4.0 * top[k] {
                top[k] = top[k].max(cross * 1.1);
            }
        }
    }
    let low = [0, 1].map(|k| if p.variables[k].lower.is_finite() { p.variables[k].lower.min(0.0) } else { -top[k] });
    let mut polygon = vec![(low[0], low[1]), (top[0], low[1]), (top[0], top[1]), (low[0], top[1])];
    let mut cut = |a: f64, b: f64, c: f64| {
        // Sutherland-Hodgman clipping by a·x + b·y <= c.
        let mut out = Vec::new();
        for i in 0..polygon.len() {
            let (p, q) = (polygon[i], polygon[(i + 1) % polygon.len()]);
            let (dp, dq) = (a * p.0 + b * p.1 - c, a * q.0 + b * q.1 - c);
            if dp <= 1e-9 {
                out.push(p);
            }
            if (dp < -1e-9 && dq > 1e-9) || (dp > 1e-9 && dq < -1e-9) {
                let t = dp / (dp - dq);
                out.push((p.0 + t * (q.0 - p.0), p.1 + t * (q.1 - p.1)));
            }
        }
        polygon = out;
    };
    let mut lines = Vec::new();
    for r in p.rows.iter().take(20) {
        let mut a = [0.0; 2];
        r.terms.iter().for_each(|(j, v)| a[*j] += v);
        if r.relation != Relation::Ge {
            cut(a[0], a[1], r.rhs);
        }
        if r.relation != Relation::Le {
            cut(-a[0], -a[1], -r.rhs);
        }
        let mut pts: Vec<(f64, f64)> = Vec::new();
        if a[1] != 0.0 {
            for x in [low[0], top[0]] {
                pts.push((x, (r.rhs - a[0] * x) / a[1]));
            }
        } else if a[0] != 0.0 {
            pts = vec![(r.rhs / a[0], low[1]), (r.rhs / a[0], top[1])];
        }
        if let [p, q] = pts[..] {
            // Clips the segment to the window.
            let (mut t0, mut t1) = (0.0f64, 1.0f64);
            for (a, b, lo, hi) in [(p.0, q.0, low[0], top[0]), (p.1, q.1, low[1], top[1])] {
                let d = b - a;
                if d.abs() > 1e-12 {
                    let (u, v) = ((lo - a) / d, (hi - a) / d);
                    t0 = t0.max(u.min(v));
                    t1 = t1.min(u.max(v));
                } else if a < lo || a > hi {
                    t1 = -1.0;
                }
            }
            if t0 < t1 {
                let at = |t: f64| (p.0 + t * (q.0 - p.0), p.1 + t * (q.1 - p.1));
                let (s, e) = (at(t0), at(t1));
                lines.push(LineSeries::new(&r.name, &[s.0, e.0], &[s.1, e.1]).dashed());
            }
        }
    }
    for (k, v) in p.variables.iter().enumerate() {
        let axis = |s: f64| if k == 0 { (s, 0.0) } else { (0.0, s) };
        if v.upper.is_finite() {
            let (a, b) = axis(1.0);
            cut(a, b, v.upper);
        }
        if v.lower.is_finite() {
            let (a, b) = axis(-1.0);
            cut(a, b, -v.lower);
        }
    }
    if let Some(first) = polygon.first().copied() {
        polygon.push(first);
        let (px, py): (Vec<f64>, Vec<f64>) = polygon.into_iter().unzip();
        lines.insert(0, LineSeries::new(t!("Región factible"), &px, &py));
    }
    Chart::new("region", t!("Región factible y óptimo"), ChartData::Scatter { points: vec![PointSet::new(t!("Óptimo"), &x[..1], &x[1..2])], lines, bands: vec![], markers: vec![], vectors: vec![] })
        .labels(&p.variables[0].name, &p.variables[1].name)
}

fn diagnostics(out: &mut AnalysisResult, spec: &LinearParams, p: &Problem, s: &Solved, sens: Option<&Sensitivity>) {
    out.assumptions.push(match s.status {
        SolveStatus::Optimal if p.is_integer() && s.gap.unwrap_or(0.0) > 1e-9 => check("optimality", t!("Optimalidad"), Status::Ok, tf!("Solución aceptada con un gap del {} respecto a la mejor cota.", pct(s.gap.unwrap_or(0.0), 2))),
        SolveStatus::Optimal => check("optimality", t!("Optimalidad"), Status::Ok, t!("El solver ha demostrado que no existe una solución mejor.")),
        _ => check(
            "optimality",
            t!("Optimalidad"),
            Status::Warn,
            s.gap.map_or(t!("El tiempo se agotó: la solución es factible, pero no se sabe a qué distancia está del óptimo.").to_string(), |g| {
                tf!("El tiempo se agotó: la solución es factible y dista como mucho un {} de la mejor cota conocida.", pct(g, 2))
            }),
        ),
    });
    let v = p.violation(&s.x);
    let mut c = if v <= 1e-6 {
        check("feasibility", t!("Factibilidad"), Status::Ok, t!("La solución cumple todas las restricciones y cotas."))
    } else {
        check("feasibility", t!("Factibilidad"), Status::Warn, tf!("La mayor desviación relativa en una restricción es {}. Revisa la escala de los coeficientes.", auto(v)))
    };
    c.statistic = Some(v);
    out.assumptions.push(c);
    if p.is_integer() {
        let mut c = check("sensitivity", t!("Análisis de sensibilidad"), Status::Warn, t!("Los modelos con variables enteras no tienen precios sombra. La relajación continua da una aproximación."));
        c.action = Some(QuickAction { label: t!("Resolver la relajación continua").into(), kind: "optim.linear".into(), params: json!({ "relax": true }), filter: None });
        out.assumptions.push(c);
    } else if let Some(r) = sens {
        let degenerate = r.rhs_ranges.iter().any(|r| r.0 == 0.0 || r.1 == 0.0);
        let alternative = p.variables.iter().enumerate().any(|(j, v)| {
            let at_bound = (s.x[j] - v.lower).abs() < 1e-7 || (s.x[j] - v.upper).abs() < 1e-7;
            at_bound && v.lower < v.upper && r.cost_ranges[j].0.min(r.cost_ranges[j].1) == 0.0
        });
        if alternative {
            out.assumptions.push(check("unique", t!("Unicidad"), Status::Warn, t!("Puede haber otras soluciones con el mismo valor objetivo.")));
        }
        if degenerate {
            out.assumptions.push(check("degenerate", t!("Degeneración"), Status::Warn, t!("El óptimo es degenerado: algunos precios sombra solo valen en un sentido (margen permitido igual a cero).")));
        }
    } else if !p.rows.is_empty() {
        out.assumptions.push(check("sensitivity", t!("Análisis de sensibilidad"), Status::Warn, t!("No se han calculado los márgenes permitidos por el tamaño o la estructura del modelo.")));
    }
    if spec.relax && (spec.variables.iter().any(|v| v.kind != Default::default()) || spec.table.as_ref().is_some_and(|t| t.kind != Default::default())) {
        out.assumptions.push(check("relaxed", t!("Relajación continua"), Status::Warn, t!("Se ha ignorado que hay variables enteras: los valores pueden ser fraccionarios.")));
    }
}

fn describe_row(r: &Row) -> String {
    format!("«{}» ({} {})", r.name, r.relation.symbol(), auto(r.rhs))
}

fn interpret(out: &mut AnalysisResult, p: &Problem, s: &Solved, sens: Option<&Sensitivity>, objective: f64, active: &[bool]) {
    let text = &mut out.interpretation;
    text.push(tf!("{} {} un valor objetivo de {}.", if s.status == SolveStatus::Optimal { t!("La solución óptima") } else { t!("La mejor solución encontrada") }, if p.sense == Sense::Maximize { t!("alcanza") } else { t!("logra") }, auto(objective)));
    let mut used: Vec<(&str, f64)> = p.variables.iter().zip(&s.x).filter(|(_, x)| x.abs() > 1e-9).map(|(v, x)| (v.name.as_str(), *x)).collect();
    let total = used.len();
    used.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
    if total > 0 {
        text.push(tf!("{} de {} variables son distintas de cero: {}{}.", total, p.variables.len(), used.iter().take(6).map(|(n, x)| format!("{n} = {}", auto(*x))).collect::<Vec<_>>().join(", "), if total > 6 { "…" } else { "" }));
    }
    if let Some(r) = sens {
        let mut o: Vec<usize> = (0..p.rows.len()).filter(|i| r.shadow_prices[*i].abs() > 1e-9).collect();
        o.sort_by(|a, b| r.shadow_prices[*b].abs().total_cmp(&r.shadow_prices[*a].abs()));
        for i in o.into_iter().take(3) {
            let y = r.shadow_prices[i];
            text.push(tf!("Una unidad más en el límite de {} {} el objetivo en {}{}.", describe_row(&p.rows[i]), if y > 0.0 { t!("aumenta") } else { t!("reduce") }, auto(y.abs()), if r.rhs_ranges[i].1.is_finite() { tf!(", válido hasta {} unidades adicionales", num(r.rhs_ranges[i].1, 2)) } else { String::new() }));
        }
    }
    let idle: Vec<&str> = p.rows.iter().zip(active).filter(|(r, a)| !**a && r.relation == Relation::Le).map(|(r, _)| r.name.as_str()).take(4).collect();
    if !idle.is_empty() {
        text.push(tf!("Queda capacidad sin usar en: {}.", idle.join(", ")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problem::{ConstraintSpec, VariableKind, VariableSpec};

    pub(crate) fn model(kind: VariableKind) -> LinearParams {
        let v = |n: &str| VariableSpec { name: n.into(), kind, ..Default::default() };
        let c = |n: &str, e: &str| ConstraintSpec { name: n.into(), expression: e.into(), ..Default::default() };
        LinearParams {
            objective: "5*x + 4*y".into(),
            variables: vec![v("x"), v("y")],
            constraints: vec![c("a", "6*x + 4*y <= 24"), c("b", "x + 2*y <= 6")],
            ..Default::default()
        }
    }

    #[test]
    fn continuous_and_integer_optima() {
        let ctx = RunContext::default();
        let r = linear(&model(VariableKind::Continuous), None, &ctx).unwrap();
        // Vertex (3, 1.5) with value 21; duals 0.75 and 0.5.
        assert!((r.metric("objective").unwrap() - 21.0).abs() < 1e-9);
        let c = r.tables.iter().find(|t| t.id == "constraints").unwrap();
        assert!((c.rows[0][6].as_f64().unwrap() - 0.75).abs() < 1e-9 && (c.rows[1][6].as_f64().unwrap() - 0.5).abs() < 1e-9);
        assert_eq!(r.charts[0].id, "region");
        let i = linear(&model(VariableKind::Integer), None, &ctx).unwrap();
        assert!((i.metric("objective").unwrap() - 20.0).abs() < 1e-9);
        assert!(i.assumptions.iter().any(|a| a.action.is_some()));
    }

    #[test]
    fn infeasible_and_unbounded_are_explained() {
        let ctx = RunContext::default();
        let mut p = model(VariableKind::Continuous);
        p.constraints.push(ConstraintSpec { name: "minimo".into(), expression: "x >= 10".into(), ..Default::default() });
        let r = linear(&p, None, &ctx).unwrap();
        assert_eq!(r.metrics[0].value, Cell::from(t!("Infactible")));
        let t = r.tables.iter().find(|t| t.id == "conflicts").unwrap();
        assert!(!t.rows.is_empty());
        // Applying the suggested limits makes the model feasible.
        let mut q = compile(&p, None).unwrap();
        for row in &t.rows {
            let Cell::Text(n) = &row[0] else { panic!() };
            q.rows.iter_mut().find(|r| r.name == *n).unwrap().rhs = row[2].as_f64().unwrap() ;
        }
        assert!(!default_backend().solve(&q, limits(&p).unwrap(), &ctx).unwrap().x.is_empty());
        p.constraints.clear();
        let r = linear(&p, None, &ctx).unwrap();
        assert_eq!(r.metrics[0].value, Cell::from(t!("No acotado")));
        assert!(r.assumptions[0].explanation.contains('x'));
    }
}
