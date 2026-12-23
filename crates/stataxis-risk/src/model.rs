//! Equation graph: compilation, evaluation order and simulation.

use stataxis_core::{t, tf};
use crate::finance::FINANCE_FUNCTIONS;
use crate::input::InputDistribution;
use crate::sampling::{iman_conover, repair_correlation, uniforms, SamplingMethod};
use rayon::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::expr::{BoundExpression, Expression};
use stataxis_core::{GraphNode, Result, RunContext, StatError};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RiskInput {
    /// Nombre usado en las ecuaciones.
    pub name: String,
    pub distribution: InputDistribution,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Equation {
    /// Variable que define la ecuación.
    pub name: String,
    /// Expresión, por ejemplo `npv(tasa, -inversion, flujo_1, flujo_2)`.
    pub expression: String,
}

/// Correlaciones de rangos entre entradas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Correlations {
    pub names: Vec<String>,
    /// Matriz cuadrada y simétrica con unos en la diagonal.
    pub matrix: Vec<Vec<f64>>,
}

pub struct CompiledModel {
    pub names: Vec<String>,
    inputs: usize,
    /// `(slot, expression)` in evaluation order.
    program: Vec<(usize, BoundExpression)>,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<(String, String)>,
}

pub struct Simulation {
    pub inputs: Vec<Vec<f64>>,
    pub outputs: Vec<Vec<f64>>,
    /// The correlation matrix had to be adjusted to be valid.
    pub repaired: bool,
}

/// Parses the equations, checks every reference and sorts them topologically.
pub fn compile(inputs: &[RiskInput], equations: &[Equation], outputs: &[String]) -> Result<CompiledModel> {
    if inputs.is_empty() {
        return Err(StatError::invalid(t!("El modelo necesita al menos una entrada incierta.")));
    }
    let model = graph(&inputs.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), equations, outputs)?;
    for i in inputs {
        i.distribution.validate().map_err(|e| StatError::invalid(tf!("Entrada «{}»: {}", i.name, e)))?;
    }
    Ok(model)
}

/// The same graph over plain names, whatever their values come from.
pub fn graph(inputs: &[&str], equations: &[Equation], outputs: &[String]) -> Result<CompiledModel> {
    if inputs.is_empty() {
        return Err(StatError::invalid(t!("El modelo necesita al menos un dato.")));
    }
    if equations.is_empty() {
        return Err(StatError::invalid(t!("El modelo necesita al menos una ecuación.")));
    }
    let names: Vec<String> = inputs.iter().copied().chain(equations.iter().map(|e| e.name.as_str())).map(|n| n.trim().to_string()).collect();
    let mut slot = HashMap::new();
    for (i, n) in names.iter().enumerate() {
        if n.is_empty() || n.contains('`') {
            return Err(StatError::invalid(t!("Todas las entradas y ecuaciones necesitan un nombre.")));
        }
        if slot.insert(n.as_str(), i).is_some() {
            return Err(StatError::invalid(tf!("El nombre «{}» está repetido en el modelo.", n)));
        }
    }
    let k = inputs.len();
    let mut parsed = Vec::with_capacity(equations.len());
    let mut deps: Vec<Vec<usize>> = Vec::with_capacity(equations.len());
    let mut edges = Vec::new();
    for e in equations {
        let x = Expression::parse_with(&e.expression, FINANCE_FUNCTIONS).map_err(|err| StatError::invalid(tf!("Ecuación «{}»: {}", e.name, err)))?;
        let mut d = Vec::new();
        for v in x.variables() {
            let s = *slot
                .get(v.as_str())
                .ok_or_else(|| StatError::invalid(tf!("La ecuación «{}» usa «{}», que no es una entrada ni otra ecuación.", e.name, v)))?;
            d.push(s);
            edges.push((v.clone(), e.name.trim().to_string()));
        }
        deps.push(d);
        parsed.push(x);
    }
    // Depth-first ordering that reports the full cycle when there is one.
    let mut state = vec![0u8; equations.len()];
    let mut order = Vec::new();
    for start in 0..equations.len() {
        visit(start, k, &deps, &names, &mut state, &mut order, &mut Vec::new())?;
    }
    let mut depth = vec![0usize; names.len()];
    for e in &order {
        depth[k + e] = 1 + deps[*e].iter().map(|d| depth[*d]).max().unwrap_or(0);
    }
    let targets: HashSet<&str> = outputs.iter().map(String::as_str).collect();
    for o in outputs {
        if !slot.contains_key(o.as_str()) {
            return Err(StatError::invalid(tf!("La salida «{}» no corresponde a ninguna ecuación.", o)));
        }
    }
    let nodes = names
        .iter()
        .enumerate()
        .map(|(i, n)| GraphNode {
            id: n.clone(),
            label: n.clone(),
            role: if targets.contains(n.as_str()) { "output" } else if i < k { "input" } else { "equation" }.into(),
            depth: depth[i],
        })
        .collect();
    let program = order
        .into_iter()
        .map(|e| Ok((k + e, parsed[e].bind(|v| slot.get(v).copied())?)))
        .collect::<Result<_>>()?;
    Ok(CompiledModel { inputs: k, program, nodes, edges, names: names.clone() })
}

fn visit(e: usize, k: usize, deps: &[Vec<usize>], names: &[String], state: &mut [u8], order: &mut Vec<usize>, path: &mut Vec<usize>) -> Result<()> {
    match state[e] {
        2 => return Ok(()),
        1 => {
            let from = path.iter().position(|p| *p == e).unwrap_or(0);
            let cycle: Vec<&str> = path[from..].iter().chain([&e]).map(|i| names[k + i].as_str()).collect();
            return Err(StatError::CircularDependency(cycle.join(" → ")));
        }
        _ => {}
    }
    state[e] = 1;
    path.push(e);
    for d in &deps[e] {
        if *d >= k {
            visit(d - k, k, deps, names, state, order, path)?;
        }
    }
    path.pop();
    state[e] = 2;
    order.push(e);
    Ok(())
}

impl CompiledModel {
    /// Evaluates the model once for the given input values.
    pub fn evaluate(&self, inputs: &[f64]) -> Vec<f64> {
        let mut env = vec![0.0; self.names.len()];
        env[..self.inputs].copy_from_slice(inputs);
        for (slot, e) in &self.program {
            env[*slot] = e.eval(&env);
        }
        env
    }

    pub fn simulate(
        &self,
        inputs: &[RiskInput],
        outputs: &[String],
        correlations: Option<&Correlations>,
        iterations: usize,
        method: SamplingMethod,
        ctx: &RunContext,
    ) -> Result<Simulation> {
        const BLOCK: usize = 4_096;
        ctx.progress(0.0, t!("Generando muestras"));
        let u = uniforms(iterations, inputs.len(), method, ctx.seed);
        let mut x = Vec::with_capacity(inputs.len());
        for (i, u) in inputs.iter().zip(&u) {
            ctx.check()?;
            x.push(i.distribution.quantiles(u));
        }
        drop(u);
        let mut repaired = false;
        if let Some(c) = correlations.filter(|c| c.names.len() > 1) {
            if c.names.len() != c.matrix.len() {
                return Err(StatError::invalid(t!("La matriz de correlaciones no coincide con la lista de entradas.")));
            }
            let idx: Vec<usize> = c
                .names
                .iter()
                .map(|n| inputs.iter().position(|i| i.name == *n).ok_or_else(|| StatError::invalid(tf!("«{}» no es una entrada del modelo.", n))))
                .collect::<Result<_>>()?;
            if idx.iter().collect::<HashSet<_>>().len() != idx.len() {
                return Err(StatError::invalid(t!("La matriz de correlaciones repite alguna entrada.")));
            }
            let (m, r) = repair_correlation(&c.matrix)?;
            repaired = r;
            let mut columns: Vec<Vec<f64>> = idx.iter().map(|i| std::mem::take(&mut x[*i])).collect();
            iman_conover(&mut columns, &m, ctx.seed)?;
            for (i, c) in idx.into_iter().zip(columns) {
                x[i] = c;
            }
        }
        ctx.check()?;
        let slots: Vec<usize> = outputs
            .iter()
            .map(|o| self.names.iter().position(|n| n == o).ok_or_else(|| StatError::NotFound(tf!("la salida «{}»", o))))
            .collect::<Result<_>>()?;
        let done = std::sync::atomic::AtomicUsize::new(0);
        let blocks: Vec<Vec<Vec<f64>>> = (0..iterations.div_ceil(BLOCK))
            .into_par_iter()
            .map(|b| {
                ctx.check()?;
                let (from, to) = (b * BLOCK, ((b + 1) * BLOCK).min(iterations));
                let mut out = vec![Vec::with_capacity(to - from); slots.len()];
                let mut env = vec![0.0; self.names.len()];
                for r in from..to {
                    for (e, c) in env.iter_mut().zip(&x) {
                        *e = c[r];
                    }
                    for (slot, e) in &self.program {
                        env[*slot] = e.eval(&env);
                    }
                    for (o, s) in out.iter_mut().zip(&slots) {
                        o.push(env[*s]);
                    }
                }
                let n = done.fetch_add(to - from, std::sync::atomic::Ordering::Relaxed) + to - from;
                ctx.progress(0.1 + 0.8 * n as f64 / iterations as f64, t!("Simulando escenarios"));
                Ok(out)
            })
            .collect::<Result<_>>()?;
        let mut result = vec![Vec::with_capacity(iterations); slots.len()];
        for b in blocks {
            for (r, o) in result.iter_mut().zip(b) {
                r.extend(o);
            }
        }
        Ok(Simulation { inputs: x, outputs: result, repaired })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(name: &str, distribution: InputDistribution) -> RiskInput {
        RiskInput { name: name.into(), distribution }
    }
    fn eq(name: &str, expression: &str) -> Equation {
        Equation { name: name.into(), expression: expression.into() }
    }
    fn normal(mean: f64, std: f64) -> InputDistribution {
        InputDistribution::Normal { mean, std }
    }

    #[test]
    fn order_does_not_depend_on_declaration() {
        let i = [input("a", normal(0.0, 1.0))];
        let m = compile(&i, &[eq("z", "y * 2"), eq("y", "a + 1")], &["z".into()]).unwrap();
        assert_eq!(m.evaluate(&[3.0]), [3.0, 8.0, 4.0]);
        assert_eq!(m.nodes.iter().map(|n| n.depth).collect::<Vec<_>>(), [0, 2, 1]);
        assert_eq!(m.nodes[1].role, "output");
    }

    #[test]
    fn explains_broken_models() {
        use stataxis_core::i18n::local;
        let i = [input("a", normal(0.0, 1.0))];
        let msg = |e: &[Equation], o: &[String]| local(&compile(&i, e, o).err().unwrap().to_string()).into_owned();
        assert!(msg(&[eq("x", "y"), eq("y", "z + a"), eq("z", "x")], &[]).contains("x → y → z → x"));
        assert!(msg(&[eq("x", "x + 1")], &[]).contains("x → x"));
        assert!(msg(&[eq("x", "q")], &[]).contains("«q»"));
        assert!(msg(&[eq("a", "1")], &[]).contains("repetido"));
        assert!(msg(&[eq("x", "a +")], &[]).contains("«x»"));
        assert!(msg(&[eq("x", "a")], &["w".into()]).contains("«w»"));
        assert!(compile(&[], &[eq("x", "1")], &[]).is_err());
    }

    #[test]
    fn simulated_moments_match_the_theory() {
        // Sum of correlated normals: var = 4 + 9 + 2·0.5·2·3.
        let i = [input("a", normal(10.0, 2.0)), input("b", normal(5.0, 3.0))];
        let m = compile(&i, &[eq("s", "a + b")], &["s".into()]).unwrap();
        let c = Correlations { names: vec!["a".into(), "b".into()], matrix: vec![vec![1.0, 0.5], vec![0.5, 1.0]] };
        let r = m.simulate(&i, &["s".into()], Some(&c), 50_000, SamplingMethod::LatinHypercube, &RunContext::new(3)).unwrap();
        let v = &r.outputs[0];
        let mean = v.iter().sum::<f64>() / 5e4;
        let var = v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / 5e4;
        assert!((mean - 15.0).abs() < 1e-3 && (var - 19.0).abs() < 0.4, "{mean} {var}");
        let again = m.simulate(&i, &["s".into()], Some(&c), 50_000, SamplingMethod::LatinHypercube, &RunContext::new(3)).unwrap();
        assert_eq!(again.outputs, r.outputs);
    }

    #[test]
    fn cancellation_stops_the_run() {
        let i = [input("a", normal(0.0, 1.0))];
        let m = compile(&i, &[eq("x", "a")], &["x".into()]).unwrap();
        let ctx = RunContext::default();
        ctx.cancel.cancel();
        assert_eq!(m.simulate(&i, &["x".into()], None, 1_000, SamplingMethod::MonteCarlo, &ctx).err(), Some(StatError::Cancelled));
    }
}
