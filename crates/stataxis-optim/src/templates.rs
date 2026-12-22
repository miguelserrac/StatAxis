//! Ready-to-run optimisation models.

use stataxis_core::{t, tf};
use crate::problem::{ConstraintSpec, LinearParams, Relation, Sense, VariableKind, VariableSpec};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize)]
pub struct Template {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub params: LinearParams,
}

fn variable(name: impl Into<String>, kind: VariableKind, cost: f64) -> VariableSpec {
    VariableSpec { name: name.into(), kind, cost, ..Default::default() }
}

fn row(name: impl Into<String>, expression: impl Into<String>) -> ConstraintSpec {
    ConstraintSpec { name: name.into(), expression: expression.into(), ..Default::default() }
}

fn parameters(p: &[(&str, f64)]) -> BTreeMap<String, f64> {
    p.iter().map(|(k, v)| ((*k).to_string(), *v)).collect()
}

fn product_mix() -> LinearParams {
    let v = |n: &str, upper: f64| VariableSpec { upper: Some(upper), ..variable(n, VariableKind::Continuous, 0.0) };
    LinearParams {
        sense: Sense::Maximize,
        objective: "margen_mesa*mesas + margen_silla*sillas + margen_estanteria*estanterias".into(),
        variables: vec![v("mesas", 60.0), v("sillas", 200.0), v("estanterias", 45.0)],
        constraints: vec![
            row(t!("Madera (m²)"), "4*mesas + 1.2*sillas + 6*estanterias <= madera"),
            row(t!("Montaje (h)"), "2*mesas + 1*sillas + 1.5*estanterias <= horas_montaje"),
            row(t!("Acabado (h)"), "1.5*mesas + 0.5*sillas + 2*estanterias <= horas_acabado"),
            row(t!("Pedido mínimo de sillas"), "sillas >= 40"),
        ],
        parameters: parameters(&[("margen_mesa", 95.0), ("margen_silla", 32.0), ("margen_estanteria", 110.0), ("madera", 420.0), ("horas_montaje", 210.0), ("horas_acabado", 150.0)]),
        ..Default::default()
    }
}

fn shifts() -> LinearParams {
    const DAYS: [(&str, f64); 7] = [("lunes", 17.0), ("martes", 13.0), ("miercoles", 15.0), ("jueves", 19.0), ("viernes", 14.0), ("sabado", 16.0), ("domingo", 11.0)];
    LinearParams {
        sense: Sense::Minimize,
        // Each person works five days in a row from the start of the shift.
        variables: DAYS.iter().map(|(d, _)| variable(format!("inicio_{d}"), VariableKind::Integer, 1.0)).collect(),
        constraints: (0..7)
            .map(|d| {
                let working: Vec<String> = (0..5).map(|k| format!("inicio_{}", DAYS[(d + 7 - k) % 7].0)).collect();
                row(tf!("Personal {}", DAYS[d].0), format!("{} >= necesidad_{}", working.join(" + "), DAYS[d].0))
            })
            .collect(),
        parameters: DAYS.iter().map(|(d, n)| (format!("necesidad_{d}"), *n)).collect(),
        ..Default::default()
    }
}

fn assignment() -> LinearParams {
    const TEAMS: [&str; 4] = ["Equipo_A", "Equipo_B", "Equipo_C", "Equipo_D"];
    const PROJECTS: [&str; 4] = ["Planta", "Almacen", "Web", "Auditoria"];
    const HOURS: [[f64; 4]; 4] = [[90.0, 75.0, 75.0, 80.0], [35.0, 85.0, 55.0, 65.0], [125.0, 95.0, 90.0, 105.0], [45.0, 110.0, 95.0, 115.0]];
    let name = |t: usize, p: usize| format!("{}_{}", TEAMS[t], PROJECTS[p]);
    let sum = |v: Vec<String>| v.join(" + ");
    let mut constraints: Vec<ConstraintSpec> = (0..4).map(|t| row(tf!("Un proyecto para {}", TEAMS[t]), format!("{} <= 1", sum((0..4).map(|p| name(t, p)).collect())))).collect();
    constraints.extend((0..4).map(|p| row(tf!("Cubrir {}", PROJECTS[p]), format!("{} = 1", sum((0..4).map(|t| name(t, p)).collect())))));
    LinearParams {
        sense: Sense::Minimize,
        variables: (0..16).map(|k| variable(name(k / 4, k % 4), VariableKind::Binary, HOURS[k / 4][k % 4])).collect(),
        constraints,
        ..Default::default()
    }
}

fn transport() -> LinearParams {
    const PLANTS: [(&str, f64); 3] = [("Bilbao", 350.0), ("Zaragoza", 600.0), ("Murcia", 325.0)];
    const CITIES: [(&str, f64); 4] = [("Madrid", 400.0), ("Barcelona", 325.0), ("Valencia", 275.0), ("Sevilla", 225.0)];
    const COST: [[f64; 4]; 3] = [[4.0, 6.1, 6.3, 8.6], [3.2, 3.0, 3.1, 8.0], [4.0, 5.9, 2.3, 5.3]];
    let name = |p: usize, c: usize| format!("{}_{}", PLANTS[p].0, CITIES[c].0);
    let mut constraints: Vec<ConstraintSpec> = (0..3)
        .map(|p| row(tf!("Oferta {}", PLANTS[p].0), format!("{} <= oferta_{}", (0..4).map(|c| name(p, c)).collect::<Vec<_>>().join(" + "), PLANTS[p].0)))
        .collect();
    constraints.extend((0..4).map(|c| row(tf!("Demanda {}", CITIES[c].0), format!("{} >= demanda_{}", (0..3).map(|p| name(p, c)).collect::<Vec<_>>().join(" + "), CITIES[c].0))));
    LinearParams {
        sense: Sense::Minimize,
        variables: (0..12).map(|k| variable(name(k / 4, k % 4), VariableKind::Continuous, COST[k / 4][k % 4])).collect(),
        constraints,
        parameters: PLANTS.iter().map(|(n, v)| (format!("oferta_{n}"), *v)).chain(CITIES.iter().map(|(n, v)| (format!("demanda_{n}"), *v))).collect(),
        ..Default::default()
    }
}

fn budget() -> LinearParams {
    // Project selection with a budget, a team limit and dependencies.
    const ITEMS: [(&str, f64, f64, f64); 6] = [
        ("Automatizacion", 520.0, 240.0, 6.0), ("Nueva_linea", 780.0, 410.0, 9.0), ("Eficiencia_energetica", 260.0, 120.0, 3.0),
        ("CRM", 310.0, 150.0, 5.0), ("Expansion_Portugal", 640.0, 330.0, 8.0), ("Formacion", 90.0, 35.0, 2.0),
    ];
    let terms = |k: usize| ITEMS.iter().map(|i| (i.0.to_string(), if k == 0 { i.2 } else { i.3 })).collect::<BTreeMap<_, _>>();
    let table = |name: &str, k: usize, rhs: f64| ConstraintSpec { name: name.into(), expression: String::new(), terms: terms(k), relation: Relation::Le, rhs };
    LinearParams {
        sense: Sense::Maximize,
        variables: ITEMS.iter().map(|i| variable(i.0, VariableKind::Binary, i.1)).collect(),
        constraints: vec![table(t!("Presupuesto (miles €)"), 0, 800.0), table(t!("Personas disponibles"), 1, 20.0), row(t!("La expansión requiere CRM"), "Expansion_Portugal <= CRM")],
        ..Default::default()
    }
}

pub fn all() -> Vec<Template> {
    vec![
        Template { id: "mezcla_produccion", title: t!("Mezcla de producción"), description: t!("Cuánto fabricar de cada producto para maximizar el margen con recursos limitados."), params: product_mix() },
        Template { id: "planificacion_turnos", title: t!("Planificación de turnos"), description: t!("Mínimo personal con turnos de cinco días seguidos que cubre la necesidad diaria."), params: shifts() },
        Template { id: "asignacion_recursos", title: t!("Asignación de recursos"), description: t!("Un equipo por proyecto con el menor número total de horas."), params: assignment() },
        Template { id: "transporte", title: t!("Transporte de coste mínimo"), description: t!("Envíos de plantas a ciudades que cubren la demanda al menor coste."), params: transport() },
        Template { id: "seleccion_proyectos", title: t!("Selección de proyectos"), description: t!("Cartera de inversiones con presupuesto, personal y dependencias."), params: budget() },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::linear;
    use stataxis_core::RunContext;

    #[test]
    fn templates_reach_known_optima() {
        let get = |id: &str| {
            let t = all().into_iter().find(|t| t.id == id).unwrap();
            linear(&t.params, None, &RunContext::default()).unwrap()
        };
        // Classic staffing problem: 23 people.
        assert!((get("planificacion_turnos").metric("objective").unwrap() - 23.0).abs() < 1e-6);
        // Classic 4x4 assignment: 275 hours.
        assert!((get("asignacion_recursos").metric("objective").unwrap() - 275.0).abs() < 1e-6);
        for t in all() {
            let r = linear(&t.params, None, &RunContext::default()).unwrap();
            assert_eq!(r.metrics.iter().find(|m| m.key == "status").unwrap().value, t!("Óptimo").into(), "{}", t.id);
            assert!(r.assumptions.iter().all(|a| a.key != "feasibility" || a.status == stataxis_core::Status::Ok));
        }
        // Transport is degenerate or not, but the basis must be recovered.
        let t = get("transporte");
        assert!(t.tables.iter().find(|t| t.id == "constraints").unwrap().rows.iter().all(|r| r[7] != stataxis_core::Cell::Null));
    }
}
