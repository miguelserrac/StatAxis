//! Declarative linear model and its compiled form.

use stataxis_core::{t, tf};
use crate::linear::{parse_constraint, parse_expression};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::{Result, StatError, Table};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Sense {
    #[default]
    Maximize,
    Minimize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VariableKind {
    #[default]
    Continuous,
    Integer,
    Binary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub enum Relation {
    #[default]
    #[serde(rename = "<=")]
    Le,
    #[serde(rename = ">=")]
    Ge,
    #[serde(rename = "=")]
    Eq,
}

impl Relation {
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Le => "≤",
            Self::Ge => "≥",
            Self::Eq => "=",
        }
    }

    pub fn flipped(self) -> Self {
        match self {
            Self::Le => Self::Ge,
            Self::Ge => Self::Le,
            Self::Eq => Self::Eq,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VariableSpec {
    pub name: String,
    #[serde(default)]
    pub kind: VariableKind,
    /// Cota inferior; vacía equivale a 0. Usa `free` para permitir negativos.
    #[serde(default)]
    pub lower: Option<f64>,
    /// Cota superior; vacía equivale a sin límite.
    #[serde(default)]
    pub upper: Option<f64>,
    /// Sin cota inferior.
    #[serde(default)]
    pub free: bool,
    /// Coeficiente en el objetivo, sumado al que tenga en `objective`.
    #[serde(default)]
    pub cost: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConstraintSpec {
    #[serde(default)]
    pub name: String,
    /// Forma legible, por ejemplo `2*mesas + 3*sillas <= madera`.
    #[serde(default)]
    pub expression: String,
    /// Alternativa a `expression`: coeficientes por variable.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub terms: BTreeMap<String, f64>,
    #[serde(default)]
    pub relation: Relation,
    #[serde(default)]
    pub rhs: f64,
}

/// Restricción cuyos coeficientes están en una columna del conjunto de datos.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ColumnConstraint {
    pub column: String,
    #[serde(default)]
    pub relation: Relation,
    pub rhs: f64,
}

/// Variables definidas por las filas de un conjunto de datos.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TableBinding {
    /// Columna con el nombre de cada variable.
    pub name: String,
    /// Columna con el coeficiente del objetivo.
    pub objective: String,
    #[serde(default)]
    pub lower: Option<String>,
    #[serde(default)]
    pub upper: Option<String>,
    #[serde(default)]
    pub kind: VariableKind,
    #[serde(default)]
    pub constraints: Vec<ColumnConstraint>,
}

fn default_time_limit() -> f64 {
    30.0
}

/// Modelo lineal o entero mixto.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LinearParams {
    #[serde(default)]
    pub sense: Sense,
    /// Función objetivo legible, por ejemplo `45*mesas + 30*sillas`.
    #[serde(default)]
    pub objective: String,
    #[serde(default)]
    pub variables: Vec<VariableSpec>,
    #[serde(default)]
    pub constraints: Vec<ConstraintSpec>,
    /// Constantes con nombre que pueden usarse en objetivo y restricciones.
    #[serde(default)]
    pub parameters: BTreeMap<String, f64>,
    /// Variables y restricciones tomadas de un conjunto de datos.
    #[serde(default)]
    pub table: Option<TableBinding>,
    /// Segundos máximos de cálculo.
    #[serde(default = "default_time_limit")]
    pub time_limit: f64,
    /// Gap relativo con el que se acepta una solución entera (0 = óptimo probado).
    #[serde(default)]
    pub mip_gap: f64,
    /// Ignora la integralidad para obtener precios sombra.
    #[serde(default)]
    pub relax: bool,
}

impl Default for LinearParams {
    fn default() -> Self {
        Self {
            sense: Sense::default(),
            objective: String::new(),
            variables: vec![],
            constraints: vec![],
            parameters: BTreeMap::new(),
            table: None,
            time_limit: default_time_limit(),
            mip_gap: 0.0,
            relax: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Variable {
    pub name: String,
    pub integer: bool,
    pub lower: f64,
    pub upper: f64,
    pub cost: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub name: String,
    pub terms: Vec<(usize, f64)>,
    pub relation: Relation,
    pub rhs: f64,
}

impl Row {
    pub fn activity(&self, x: &[f64]) -> f64 {
        self.terms.iter().map(|(j, a)| a * x[*j]).sum()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub sense: Sense,
    pub variables: Vec<Variable>,
    pub rows: Vec<Row>,
    pub offset: f64,
}

pub const MAX_VARIABLES: usize = 20_000;

impl Problem {
    pub fn is_integer(&self) -> bool {
        self.variables.iter().any(|v| v.integer)
    }

    pub fn objective(&self, x: &[f64]) -> f64 {
        self.offset + self.variables.iter().zip(x).map(|(v, x)| v.cost * x).sum::<f64>()
    }

    /// Largest violation of rows and bounds, relative to their magnitude.
    pub fn violation(&self, x: &[f64]) -> f64 {
        let rows = self.rows.iter().map(|r| {
            let gap = r.activity(x) - r.rhs;
            let v = match r.relation {
                Relation::Le => gap,
                Relation::Ge => -gap,
                Relation::Eq => gap.abs(),
            };
            v / (1.0 + r.rhs.abs())
        });
        let bounds = self.variables.iter().zip(x).map(|(v, x)| (v.lower - x).max(x - v.upper) / (1.0 + x.abs()));
        rows.chain(bounds).fold(0.0, f64::max)
    }
}

/// Builds the numeric problem, checking names, bounds and coefficients.
pub fn compile(p: &LinearParams, table: Option<&Table>) -> Result<Problem> {
    let mut variables: Vec<Variable> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut add = |v: Variable| -> Result<()> {
        if v.name.trim().is_empty() {
            return Err(StatError::invalid(t!("Todas las variables necesitan un nombre.")));
        }
        if v.lower.is_nan() || v.upper.is_nan() || v.lower > v.upper {
            return Err(StatError::invalid(tf!("La variable «{}» tiene una cota inferior mayor que la superior.", v.name)));
        }
        if !v.cost.is_finite() {
            return Err(StatError::invalid(tf!("El coeficiente de «{}» en el objetivo no es un número.", v.name)));
        }
        if index.insert(v.name.clone(), variables.len()).is_some() {
            return Err(StatError::invalid(tf!("La variable «{}» está repetida.", v.name)));
        }
        variables.push(v);
        Ok(())
    };
    for v in &p.variables {
        let binary = v.kind == VariableKind::Binary;
        let lower = v.lower.unwrap_or(if v.free { f64::NEG_INFINITY } else { 0.0 });
        let upper = v.upper.unwrap_or(f64::INFINITY);
        add(Variable {
            name: v.name.trim().to_string(),
            integer: v.kind != VariableKind::Continuous && !p.relax,
            lower: if binary { lower.max(0.0) } else { lower },
            upper: if binary { upper.min(1.0) } else { upper },
            cost: v.cost,
        })?;
    }
    let mut rows = Vec::new();
    if let Some(b) = &p.table {
        let t = table.ok_or_else(|| StatError::invalid(t!("El modelo enlaza variables con una tabla, pero no hay ningún conjunto de datos seleccionado.")))?;
        let names = t.factor(&b.name)?;
        let cost = t.numeric(&b.objective)?;
        let bound = |c: &Option<String>| c.as_ref().filter(|c| !c.is_empty()).map(|c| t.numeric(c)).transpose();
        let (lower, upper) = (bound(&b.lower)?, bound(&b.upper)?);
        let first = p.variables.len();
        let binary = b.kind == VariableKind::Binary;
        for i in 0..t.n_rows() {
            let name = names.codes[i].map(|c| names.levels[c].clone()).ok_or_else(|| StatError::invalid(tf!("La fila {} de la tabla no tiene nombre de variable.", i + 1)))?;
            let or = |v: Option<&[f64]>, d: f64| v.map(|v| v[i]).filter(|v| v.is_finite()).unwrap_or(d);
            add(Variable {
                name,
                integer: b.kind != VariableKind::Continuous && !p.relax,
                lower: or(lower, 0.0),
                upper: or(upper, if binary { 1.0 } else { f64::INFINITY }),
                cost: cost[i],
            })?;
        }
        for c in &b.constraints {
            let a = t.numeric(&c.column)?;
            if a.iter().any(|v| !v.is_finite()) {
                return Err(StatError::invalid(tf!("La columna «{}» tiene valores ausentes y no puede usarse como coeficientes.", c.column)));
            }
            rows.push(Row {
                name: c.column.clone(),
                terms: a.iter().enumerate().filter(|(_, v)| **v != 0.0).map(|(i, v)| (first + i, *v)).collect(),
                relation: c.relation,
                rhs: c.rhs,
            });
        }
    }
    if variables.is_empty() {
        return Err(StatError::invalid(t!("El modelo no tiene variables de decisión.")));
    }
    if variables.len() > MAX_VARIABLES {
        return Err(StatError::invalid(t!("El modelo supera las 20.000 variables admitidas.")));
    }
    if let Some(n) = p.parameters.keys().find(|n| index.contains_key(*n)) {
        return Err(StatError::invalid(tf!("«{}» es a la vez variable y parámetro.", n)));
    }
    let find = |n: &str, place: &str| {
        index.get(n).copied().ok_or_else(|| StatError::invalid(tf!("{} usa «{}», que no es una variable ni un parámetro del modelo.", place, n)))
    };
    let mut offset = 0.0;
    if !p.objective.trim().is_empty() {
        let e = parse_expression(&p.objective, &p.parameters)?;
        for (n, c) in e.terms {
            variables[find(&n, t!("El objetivo"))?].cost += c;
        }
        offset = e.constant;
    }
    for (i, c) in p.constraints.iter().enumerate() {
        let name = if c.name.trim().is_empty() { format!("R{}", i + 1) } else { c.name.trim().to_string() };
        let place = tf!("La restricción «{}»", name);
        if c.expression.trim().is_empty() {
            let terms = c.terms.iter().filter(|(_, a)| **a != 0.0).map(|(n, a)| Ok((find(n, &place)?, *a))).collect::<Result<Vec<_>>>()?;
            if terms.is_empty() {
                return Err(StatError::invalid(tf!("{} está vacía.", place)));
            }
            rows.push(Row { name, terms, relation: c.relation, rhs: c.rhs });
        } else {
            let parsed = parse_constraint(&c.expression, &p.parameters)?;
            let double = parsed.len() > 1;
            for (k, (e, relation, rhs)) in parsed.into_iter().enumerate() {
                rows.push(Row {
                    name: if double { format!("{name} ({})", [t!("mín."), t!("máx.")][k.min(1)]) } else { name.clone() },
                    terms: e.terms.iter().map(|(n, a)| Ok((find(n, &place)?, *a))).collect::<Result<_>>()?,
                    relation,
                    rhs,
                });
            }
        }
    }
    if rows.iter().any(|r| !r.rhs.is_finite() || r.terms.iter().any(|t| !t.1.is_finite())) {
        return Err(StatError::invalid(t!("Hay coeficientes o límites que no son números finitos.")));
    }
    Ok(Problem { sense: p.sense, variables, rows, offset })
}

#[cfg(test)]
mod tests {
    use super::*;
    use stataxis_core::Column;

    fn var(name: &str) -> VariableSpec {
        VariableSpec { name: name.into(), ..Default::default() }
    }

    #[test]
    fn compiles_readable_models() {
        let p = LinearParams {
            objective: "beneficio*x + 2*y + 5".into(),
            variables: vec![var("x"), VariableSpec { kind: VariableKind::Binary, cost: 1.0, ..var("y") }],
            constraints: vec![
                ConstraintSpec { expression: "1 <= x + y <= tope".into(), ..Default::default() },
                ConstraintSpec { name: "r".into(), terms: BTreeMap::from([("x".into(), 2.0)]), relation: Relation::Ge, rhs: 1.0, ..Default::default() },
            ],
            parameters: BTreeMap::from([("beneficio".into(), 3.0), ("tope".into(), 9.0)]),
            ..Default::default()
        };
        let m = compile(&p, None).unwrap();
        assert_eq!((m.variables[0].cost, m.variables[1].cost, m.variables[1].upper, m.offset), (3.0, 3.0, 1.0, 5.0));
        assert_eq!(m.rows.iter().map(|r| stataxis_core::i18n::local(&r.name)).collect::<Vec<_>>(), ["R1 (mín.)", "R1 (máx.)", "r"]);
        assert!(m.is_integer() && !compile(&LinearParams { relax: true, ..p.clone() }, None).unwrap().is_integer());
        assert!(m.violation(&[1.0, 1.0]) == 0.0 && m.violation(&[20.0, 1.0]) > 0.5);
        let bad = LinearParams { objective: "z".into(), ..p.clone() };
        assert!(stataxis_core::i18n::local(&compile(&bad, None).unwrap_err().to_string()).contains("«z»"));
        let twice = LinearParams { variables: vec![var("x"), var("x")], ..p };
        assert!(compile(&twice, None).is_err());
    }

    #[test]
    fn rows_of_a_dataset_become_variables() {
        let t = Table::new(vec![
            Column::text("producto", &["a", "b"].map(Some)),
            Column::numeric("margen", vec![3.0, 4.0]),
            Column::numeric("horas", vec![1.0, 2.0]),
            Column::numeric("max", vec![5.0, f64::NAN]),
        ]);
        let p = LinearParams {
            table: Some(TableBinding {
                name: "producto".into(),
                objective: "margen".into(),
                upper: Some("max".into()),
                constraints: vec![ColumnConstraint { column: "horas".into(), relation: Relation::Le, rhs: 8.0 }],
                ..Default::default()
            }),
            constraints: vec![ConstraintSpec { expression: "a + b <= 6".into(), ..Default::default() }],
            ..Default::default()
        };
        let m = compile(&p, Some(&t)).unwrap();
        assert_eq!((m.variables[0].upper, m.variables[1].upper), (5.0, f64::INFINITY));
        assert_eq!(m.rows[0].terms, [(0, 1.0), (1, 2.0)]);
        assert!(compile(&p, None).is_err());
    }
}
