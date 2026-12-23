//! Runs the same linear model under several sets of parameters.

use stataxis_core::{t, tf};
use crate::analysis::{check, limits};
use crate::backend::{default_backend, SolveStatus};
use crate::problem::{compile, LinearParams, Problem};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::auto;
use stataxis_core::{
    AnalysisResult, BarSeries, Cell, Chart, ChartData, Metric, Module, NumberFormat as Nf, Result, ResultTable, RunContext, Section, StatError, Status, Table,
};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Scenario {
    /// Nombre, por ejemplo Base, Optimista o Pesimista.
    pub name: String,
    /// Valores que sustituyen a los parámetros del modelo.
    #[serde(default)]
    pub values: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ParameterLink {
    /// Parámetro del modelo de optimización.
    pub parameter: String,
    /// Entrada o salida de la simulación de Monte Carlo.
    pub variable: String,
    /// Un valor alto es desfavorable (costes): intercambia P10 y P90.
    #[serde(default)]
    pub inverse: bool,
}

/// Enlace con los percentiles P10, P50 y P90 de una simulación de riesgo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SimulationLink {
    /// Identificador del resultado de la simulación.
    pub result_id: String,
    pub links: Vec<ParameterLink>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScenarioParams {
    pub model: LinearParams,
    /// Escenarios definidos a mano; el modelo original se añade como Base si falta.
    #[serde(default)]
    pub scenarios: Vec<Scenario>,
    /// Genera los escenarios Pesimista, Base y Optimista desde una simulación.
    #[serde(default)]
    pub simulation: Option<SimulationLink>,
}

struct Run {
    name: String,
    problem: Problem,
    status: SolveStatus,
    x: Vec<f64>,
}

/// `percentiles` is the `payload.percentiles` object of the linked simulation.
pub fn scenarios(p: &ScenarioParams, table: Option<&Table>, percentiles: Option<&serde_json::Value>, ctx: &RunContext) -> Result<AnalysisResult> {
    let mut list = p.scenarios.clone();
    if let Some(link) = &p.simulation {
        let source = percentiles.ok_or_else(|| StatError::NotFound(tf!("la simulación «{}»", link.result_id)))?;
        for (name, low_side) in [(t!("Pesimista"), Some(true)), ("Base", None), (t!("Optimista"), Some(false))] {
            let mut values = BTreeMap::new();
            for l in &link.links {
                let key = match low_side {
                    None => "p50",
                    Some(low) if low != l.inverse => "p10",
                    Some(_) => "p90",
                };
                let v = source
                    .get(&l.variable)
                    .and_then(|v| v.get(key))
                    .and_then(serde_json::Value::as_f64)
                    .ok_or_else(|| StatError::NotFound(tf!("la variable «{}» en la simulación", l.variable)))?;
                values.insert(l.parameter.clone(), v);
            }
            list.push(Scenario { name: name.into(), values });
        }
    }
    if list.is_empty() {
        return Err(StatError::invalid(t!("Define al menos un escenario o enlaza una simulación.")));
    }
    if !list.iter().any(|s| s.name.eq_ignore_ascii_case("base")) {
        list.insert(0, Scenario { name: "Base".into(), values: BTreeMap::new() });
    }
    if list.len() > 50 {
        return Err(StatError::invalid(t!("El máximo es de 50 escenarios.")));
    }
    for (i, s) in list.iter().enumerate() {
        if list[..i].iter().any(|o| o.name == s.name) {
            return Err(StatError::invalid(tf!("El escenario «{}» está repetido.", s.name)));
        }
        if let Some(k) = s.values.keys().find(|k| !p.model.parameters.contains_key(*k)) {
            return Err(StatError::invalid(tf!("El escenario «{}» cambia «{}», que no es un parámetro del modelo.", s.name, k)));
        }
    }
    let l = limits(&p.model)?;
    let mut runs: Vec<Run> = Vec::new();
    for (i, s) in list.iter().enumerate() {
        ctx.progress(i as f64 / list.len() as f64, &tf!("Resolviendo «{}»", s.name));
        let mut m = p.model.clone();
        m.parameters.extend(s.values.clone());
        let problem = compile(&m, table)?;
        let r = default_backend().solve(&problem, l, ctx)?;
        runs.push(Run { name: s.name.clone(), problem, status: r.status, x: r.x });
    }
    let base = runs.iter().position(|r| r.name.eq_ignore_ascii_case("base")).unwrap_or(0);
    let value = |r: &Run| if r.x.is_empty() { f64::NAN } else { r.problem.objective(&r.x) };

    let mut out = AnalysisResult::new(Module::Solver, t!("Comparación de escenarios"));
    out.subtitle = list.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(" · ");
    for (i, r) in runs.iter().enumerate().take(6) {
        out.metrics.push(Metric::new(&format!("objective_{i}"), &tf!("Objetivo · {}", r.name), value(r)));
    }
    let mut summary = ResultTable::new(
        "scenarios",
        t!("Resultado por escenario"),
        &[(t!("Escenario"), Nf::Auto), (t!("Estado"), Nf::Auto), (t!("Objetivo"), Nf::Auto), (t!("Diferencia con Base"), Nf::Auto), (t!("Objetivo con la solución Base"), Nf::Auto), (t!("Solución Base factible"), Nf::Auto)],
    );
    let mut robust = Vec::new();
    for r in &runs {
        let (mut kept, mut feasible) = (Cell::Null, Cell::Null);
        if !runs[base].x.is_empty() {
            let ok = r.problem.violation(&runs[base].x) <= 1e-6;
            feasible = ok.into();
            if ok {
                kept = r.problem.objective(&runs[base].x).into();
            } else {
                robust.push(r.name.clone());
            }
        }
        summary.push(vec![r.name.as_str().into(), r.status.label().into(), value(r).into(), (value(r) - value(&runs[base])).into(), kept, feasible]);
    }
    out.tables.push(summary);
    let keys: Vec<&String> = p.model.parameters.keys().filter(|k| list.iter().any(|s| s.values.contains_key(*k))).collect();
    let columns = |first: &str| {
        let mut h = vec![(first.to_string(), Nf::Auto)];
        h.extend(runs.iter().map(|r| (r.name.clone(), Nf::Auto)));
        h
    };
    fn build(id: &str, title: &str, heads: &[(String, Nf)]) -> ResultTable {
        ResultTable::new(id, title, &heads.iter().map(|(s, f)| (s.as_str(), *f)).collect::<Vec<_>>())
    }
    if !keys.is_empty() {
        let mut t = build("parameters", t!("Parámetros por escenario"), &columns(t!("Parámetro")));
        for k in keys {
            let mut row: Vec<Cell> = vec![k.as_str().into()];
            row.extend(list.iter().map(|s| Cell::from(s.values.get(k).copied().unwrap_or(p.model.parameters[k]))));
            t.push(row);
        }
        out.tables.push(t);
    }
    let names = &runs[0].problem.variables;
    let mut shown: Vec<(usize, f64)> = (0..names.len())
        .map(|j| (j, runs.iter().filter(|r| !r.x.is_empty()).map(|r| r.x[j].abs()).fold(0.0, f64::max)))
        .filter(|v| v.1 > 1e-9)
        .collect();
    let mut t = build("decisions", t!("Decisiones por escenario"), &columns(t!("Variable")));
    for (j, _) in shown.iter().take(500) {
        let mut row: Vec<Cell> = vec![names[*j].name.as_str().into()];
        row.extend(runs.iter().map(|r| Cell::from(r.x.get(*j).copied())));
        t.push(row);
    }
    out.tables.push(t);
    out.charts.push(
        Chart::new(
            "objective",
            t!("Valor objetivo por escenario"),
            ChartData::Bar { categories: runs.iter().map(|r| r.name.clone()).collect(), series: vec![BarSeries { name: t!("Objetivo").into(), values: runs.iter().map(value).collect(), ..Default::default() }], horizontal: false, stacked: false, markers: vec![], lines: vec![] },
        )
        .labels("", t!("Objetivo")),
    );
    shown.sort_by(|a, b| b.1.total_cmp(&a.1));
    shown.truncate(12);
    out.charts.push(
        Chart::new(
            "decisions",
            t!("Decisiones por escenario"),
            ChartData::Bar {
                categories: shown.iter().map(|(j, _)| names[*j].name.clone()).collect(),
                series: runs.iter().take(6).map(|r| BarSeries { name: r.name.clone(), values: shown.iter().map(|(j, _)| r.x.get(*j).copied().unwrap_or(f64::NAN)).collect(), ..Default::default() }).collect(),
                horizontal: false,
                stacked: false,
                markers: vec![],
                lines: vec![],
            },
        )
        .labels("", t!("Valor"))
        .section(Section::Summary),
    );
    let failed: Vec<&str> = runs.iter().filter(|r| r.x.is_empty()).map(|r| r.name.as_str()).collect();
    out.assumptions.push(if failed.is_empty() {
        check("solved", t!("Escenarios resueltos"), Status::Ok, tf!("Los {} escenarios tienen solución.", runs.len()))
    } else {
        check("solved", t!("Escenarios resueltos"), Status::Violated, tf!("Sin solución en: {}.", failed.join(", ")))
    });
    if !runs[base].x.is_empty() {
        out.assumptions.push(if robust.is_empty() {
            check("robust", t!("Robustez de la solución Base"), Status::Ok, t!("La solución Base sigue siendo factible en todos los escenarios."))
        } else {
            check("robust", t!("Robustez de la solución Base"), Status::Warn, tf!("La solución Base incumple alguna restricción en: {}.", robust.join(", ")))
        });
    }
    let ok: Vec<&Run> = runs.iter().filter(|r| !r.x.is_empty()).collect();
    if let (Some(lo), Some(hi)) = (ok.iter().min_by(|a, b| value(a).total_cmp(&value(b))), ok.iter().max_by(|a, b| value(a).total_cmp(&value(b)))) {
        out.interpretation.push(tf!("El objetivo va de {} en «{}» a {} en «{}».", auto(value(lo)), lo.name, auto(value(hi)), hi.name));
    }
    let stable: Vec<&str> = (0..names.len())
        .filter(|j| {
            let v: Vec<f64> = ok.iter().map(|r| r.x[*j]).collect();
            v.first().is_some_and(|f| f.abs() > 1e-9 && v.iter().all(|x| (x - f).abs() <= 1e-6 * (1.0 + f.abs())))
        })
        .take(8)
        .map(|j| names[j].name.as_str())
        .collect();
    if ok.len() > 1 && !stable.is_empty() {
        out.interpretation.push(tf!("Decisiones que no cambian entre escenarios: {}.", stable.join(", ")));
    }
    out.payload = json!({ "scenarios": runs.iter().map(|r| json!({ "name": r.name, "status": r.status, "objective": value(r).is_finite().then(|| value(r)) })).collect::<Vec<_>>() });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problem::{ConstraintSpec, VariableSpec};

    fn params() -> ScenarioParams {
        let v = |n: &str| VariableSpec { name: n.into(), ..Default::default() };
        ScenarioParams {
            model: LinearParams {
                objective: "precio*x + 2*y".into(),
                variables: vec![v("x"), v("y")],
                constraints: vec![ConstraintSpec { name: "cap".into(), expression: "x + y <= capacidad".into(), ..Default::default() }],
                parameters: BTreeMap::from([("precio".into(), 3.0), ("capacidad".into(), 10.0)]),
                ..Default::default()
            },
            scenarios: vec![],
            simulation: None,
        }
    }

    #[test]
    fn manual_scenarios() {
        let mut p = params();
        p.scenarios = vec![Scenario { name: "Pesimista".into(), values: BTreeMap::from([("precio".into(), 1.0), ("capacidad".into(), 8.0)]) }];
        let r = scenarios(&p, None, None, &RunContext::default()).unwrap();
        assert_eq!(r.metrics.iter().map(|m| m.value.as_f64().unwrap().round()).collect::<Vec<_>>(), [30.0, 16.0]);
        assert!(r.assumptions.iter().any(|a| a.key == "robust" && a.status == Status::Warn));
        p.scenarios[0].values.insert("nada".into(), 1.0);
        assert!(scenarios(&p, None, None, &RunContext::default()).is_err());
        assert!(scenarios(&params(), None, None, &RunContext::default()).is_err());
    }

    #[test]
    fn linked_to_a_simulation() {
        let mut p = params();
        p.simulation = Some(SimulationLink { result_id: "r1".into(), links: vec![ParameterLink { parameter: "capacidad".into(), variable: "demanda".into(), inverse: false }] });
        let q = json!({ "demanda": { "p10": 5.0, "p50": 9.0, "p90": 12.0 } });
        let r = scenarios(&p, None, Some(&q), &RunContext::default()).unwrap();
        assert_eq!(r.metrics.iter().map(|m| m.value.as_f64().unwrap().round()).collect::<Vec<_>>(), [15.0, 27.0, 36.0]);
        assert!(scenarios(&p, None, None, &RunContext::default()).is_err());
    }
}
