//! Choice of the terms of a regression and comparison of fitted models.

use crate::analysis::{action, check_alpha, regression, RegressionMethod, RegressionParams};
use crate::factorial::aic;
use crate::formula::{Design, Formula};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use stataxis_core::format::{auto, num};
use stataxis_core::{t, tf, AnalysisResult, BarSeries, Cell, Chart, ChartData, Metric, Module, NumberFormat as Nf, Result, ResultTable, RunContext, StatError, Status, Table};
use stataxis_stats::dist::f_sf;
use stataxis_stats::linalg::{from_columns, least_squares};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Empieza con todos los términos y va quitando.
    #[default]
    Backward,
    /// Empieza sin términos y va añadiendo.
    Forward,
    /// Añade términos y en cada paso revisa los que ya estaban.
    Stepwise,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Criterion {
    /// Valor p de cada término.
    #[default]
    P,
    /// Criterio de información de Akaike.
    Aic,
}

fn default_enter() -> f64 {
    0.05
}
fn default_remove() -> f64 {
    0.10
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SelectionParams {
    /// Fórmula con todos los términos candidatos.
    pub formula: String,
    #[serde(default)]
    pub direction: Direction,
    #[serde(default)]
    pub criterion: Criterion,
    /// Un término entra si su valor p es menor.
    #[serde(default = "default_enter")]
    pub p_enter: f64,
    /// Un término sale si su valor p es mayor.
    #[serde(default = "default_remove")]
    pub p_remove: f64,
}

struct Step {
    term: usize,
    added: bool,
    p: f64,
}

struct Search<'a> {
    formula: &'a Formula,
    design: &'a Design,
}

impl Search<'_> {
    /// Residual sum of squares and number of coefficients with some terms.
    fn sse(&self, terms: &[usize]) -> Result<(f64, usize)> {
        let d = self.design;
        let columns: Vec<Vec<f64>> = (0..d.p())
            .filter(|j| d.owner[*j].is_none_or(|o| terms.contains(&o)))
            .map(|j| (0..d.n()).map(|i| d.x[(i, j)]).collect())
            .collect();
        if columns.is_empty() {
            return Ok((d.y.iter().map(|y| y * y).sum(), 0));
        }
        let (beta, _) = least_squares(from_columns(&columns).as_ref(), &d.y, t!("la regresión lineal"))?;
        let sse = (0..d.n()).map(|i| (d.y[i] - columns.iter().zip(&beta).map(|(c, b)| c[i] * b).sum::<f64>()).powi(2)).sum();
        Ok((sse, columns.len()))
    }

    /// Partial F test of the terms that tell two nested models apart.
    fn partial(&self, small: (f64, usize), large: (f64, usize)) -> f64 {
        let (q, df) = ((large.1 - small.1) as f64, self.design.n() as f64 - large.1 as f64);
        if q == 0.0 || df <= 0.0 {
            return f64::NAN;
        }
        f_sf(((small.0 - large.0).max(0.0) / q) / (large.0 / df), q, df)
    }

    fn removable(&self, terms: &[usize]) -> Vec<usize> {
        terms.iter().copied().filter(|t| !terms.iter().any(|o| o != t && self.formula.requires(*o, *t))).collect()
    }

    fn addable(&self, terms: &[usize]) -> Vec<usize> {
        let all = 0..self.formula.len();
        all.clone().filter(|t| !terms.contains(t) && all.clone().all(|o| o == *t || !self.formula.requires(*t, o) || terms.contains(&o))).collect()
    }

    /// Best removal and best addition with their p-values and AIC.
    #[allow(clippy::type_complexity)]
    fn candidates(&self, terms: &[usize]) -> Result<(Vec<(usize, f64, f64)>, Vec<(usize, f64, f64)>)> {
        let n = self.design.n();
        let now = self.sse(terms)?;
        let without = |t: usize| terms.iter().copied().filter(|x| *x != t).collect::<Vec<_>>();
        let out = self.removable(terms).into_iter().map(|t| self.sse(&without(t)).map(|s| (t, self.partial(s, now), aic(s.0, n, s.1)))).collect::<Result<_>>()?;
        // A candidate that is a combination of the others cannot enter.
        let into = self
            .addable(terms)
            .into_iter()
            .filter_map(|t| self.sse(&[terms, &[t]].concat()).ok().map(|s| (t, self.partial(now, s), aic(s.0, n, s.1))))
            .collect();
        Ok((out, into))
    }

    fn run(&self, p: &SelectionParams, ctx: &RunContext) -> Result<(Vec<usize>, Vec<Step>)> {
        let n = self.design.n();
        let mut terms: Vec<usize> = if p.direction == Direction::Backward { (0..self.formula.len()).collect() } else { vec![] };
        let mut steps = Vec::new();
        let (can_remove, can_add) = (p.direction != Direction::Forward, p.direction != Direction::Backward);
        for _ in 0..4 * self.formula.len() + 10 {
            ctx.check()?;
            let (out, into) = self.candidates(&terms)?;
            let out = if can_remove { out } else { vec![] };
            let into = if can_add { into } else { vec![] };
            let step = match p.criterion {
                Criterion::P => {
                    let leaves = out.iter().filter(|c| c.1 > p.p_remove).max_by(|a, b| a.1.total_cmp(&b.1)).map(|c| Step { term: c.0, added: false, p: c.1 });
                    leaves.or_else(|| into.iter().filter(|c| c.1 < p.p_enter).min_by(|a, b| a.1.total_cmp(&b.1)).map(|c| Step { term: c.0, added: true, p: c.1 }))
                }
                Criterion::Aic => {
                    let s = self.sse(&terms)?;
                    let all = out.iter().map(|c| (c, false)).chain(into.iter().map(|c| (c, true)));
                    all.min_by(|a, b| a.0 .2.total_cmp(&b.0 .2)).filter(|c| c.0 .2 < aic(s.0, n, s.1) - 1e-9).map(|(c, added)| Step { term: c.0, added, p: c.1 })
                }
            };
            let Some(s) = step else { break };
            if s.added {
                terms.push(s.term);
                terms.sort_unstable();
            } else {
                terms.retain(|t| *t != s.term);
            }
            steps.push(s);
        }
        Ok((terms, steps))
    }
}

pub fn selection(t: &Table, p: &SelectionParams, ctx: &RunContext) -> Result<AnalysisResult> {
    check_alpha(p.p_enter)?;
    check_alpha(p.p_remove)?;
    if p.criterion == Criterion::P && p.p_remove < p.p_enter {
        return Err(StatError::invalid(t!("El valor p para salir debe ser mayor o igual que el de entrar, o la selección no terminaría.")));
    }
    let f = Formula::parse(&p.formula)?;
    if f.is_empty() {
        return Err(StatError::invalid(t!("La fórmula no tiene términos entre los que elegir.")));
    }
    let d = f.design(t)?;
    let search = Search { formula: &f, design: &d };
    let (terms, steps) = search.run(p, ctx)?;
    let formula = f.with_terms(&terms);
    let how = match p.direction {
        Direction::Backward => t!("hacia atrás"),
        Direction::Forward => t!("hacia delante"),
        Direction::Stepwise => t!("paso a paso"),
    };
    let mut table = ResultTable::new(
        "steps",
        &tf!("Pasos de la selección {}", how),
        &[(t!("Paso"), Nf::Integer), (t!("Cambio"), Nf::Auto), (t!("Término"), Nf::Auto), (t!("Valor p"), Nf::PValue), (t!("Términos"), Nf::Integer), ("R²", Nf::Auto), (t!("Error est. residual"), Nf::Auto), ("AIC", Nf::Auto)],
    );
    let my = d.y.iter().sum::<f64>() / d.n() as f64;
    let sst: f64 = d.y.iter().map(|y| (y - if d.intercept { my } else { 0.0 }).powi(2)).sum();
    let mut now: Vec<usize> = if p.direction == Direction::Backward { (0..f.len()).collect() } else { vec![] };
    let mut line = |i: usize, change: &str, term: String, pv: f64, now: &[usize]| -> Result<()> {
        let (sse, k) = search.sse(now)?;
        table.push(vec![i.into(), change.into(), term.into(), pv.into(), now.len().into(), (1.0 - sse / sst).into(), (sse / (d.n() - k) as f64).sqrt().into(), aic(sse, d.n(), k).into()]);
        Ok(())
    };
    line(0, t!("Inicio"), String::new(), f64::NAN, &now)?;
    for (i, s) in steps.iter().enumerate() {
        if s.added {
            now.push(s.term);
        } else {
            now.retain(|t| *t != s.term);
        }
        line(i + 1, if s.added { t!("Entra") } else { t!("Sale") }, f.term(s.term), s.p, &now)?;
    }
    let mut left = ResultTable::new("terms", t!("Términos candidatos"), &[(t!("Término"), Nf::Auto), (t!("En el modelo final"), Nf::Auto), (t!("Valor p"), Nf::PValue)]);
    let last = search.sse(&terms)?;
    for k in 0..f.len() {
        let inside = terms.contains(&k);
        // With the final model: what it would lose without the term or gain with it.
        let pv = if inside {
            search.sse(&terms.iter().copied().filter(|x| *x != k).collect::<Vec<_>>()).map(|s| search.partial(s, last))
        } else {
            search.sse(&[&terms[..], &[k]].concat()).map(|s| search.partial(last, s))
        };
        left.push(vec![f.term(k).into(), Cell::Bool(inside), pv.unwrap_or(f64::NAN).into()]);
    }
    let mut out = if terms.is_empty() {
        let mut r = AnalysisResult::new(Module::Models, "");
        r.interpretation.push(t!("Ningún término aporta lo suficiente: el mejor modelo es la media de la respuesta.").into());
        r
    } else {
        regression(t, &RegressionParams { formula: formula.clone(), method: RegressionMethod::Ols, weights: None, hc3: false, alpha: 0.05, l1_ratio: 0.5, folds: 10 }, ctx)?
    };
    out.title = tf!("Selección de variables {} · {}", how, d.response);
    out.subtitle = formula.clone();
    if let Some(fit) = out.payload.get_mut("fit").and_then(Value::as_object_mut) {
        fit.insert("title".into(), out.title.clone().into());
    }
    let rule = match p.criterion {
        Criterion::P => tf!("Criterio: valor p (entra si p < {}, sale si p > {}).", num(p.p_enter, 2), num(p.p_remove, 2)),
        Criterion::Aic => t!("Criterio: menor AIC.").to_string(),
    };
    out.interpretation.insert(0, tf!("{} Quedan {} de {} términos en {} pasos.", rule, terms.len(), f.len(), steps.len()));
    let mut c = crate::analysis::check("selection", t!("Inferencia tras la selección"), Status::Warn, t!("Los valores p del modelo final son optimistas, porque los mismos datos han servido para elegir los términos. Confírmalo con datos nuevos si es posible."));
    c.action = action(t!("Abrir como regresión"), "models.regression", json!({ "formula": formula }));
    out.assumptions.push(c);
    out.tables.insert(0, table);
    out.tables.insert(1, left);
    Ok(out)
}

// ----------------------------------------------------------------- comparison

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CompareParams {
    /// Identificadores de resultados de ANOVA, regresión o selección de variables.
    pub results: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct FitSummary {
    title: String,
    model: String,
    kind: String,
    response: String,
    n: usize,
    parameters: usize,
    sse: f64,
    sst: f64,
    df: f64,
    sigma: f64,
    aic: f64,
}

pub fn compare(p: &CompareParams, payload_of: &dyn Fn(&str) -> Option<Value>) -> Result<AnalysisResult> {
    if !(2..=20).contains(&p.results.len()) {
        return Err(StatError::invalid(t!("Elige entre 2 y 20 modelos.")));
    }
    let fits: Vec<FitSummary> = p
        .results
        .iter()
        .map(|id| {
            let v = payload_of(id).ok_or_else(|| StatError::invalid(t!("Uno de los modelos elegidos ya no existe.")))?;
            FitSummary::deserialize(&v["fit"]).map_err(|_| StatError::invalid(t!("Solo se pueden comparar resultados de ANOVA multifactorial, regresión lineal y selección de variables.")))
        })
        .collect::<Result<_>>()?;
    let mut out = AnalysisResult::new(Module::Models, t!("Comparación de modelos"));
    out.subtitle = fits[0].response.clone();
    let mut table = ResultTable::new(
        "comparison",
        t!("Comparación de modelos"),
        &[
            (t!("Modelo"), Nf::Auto),
            (t!("Tipo"), Nf::Auto),
            (t!("Efectos"), Nf::Auto),
            (t!("Respuesta"), Nf::Auto),
            ("n", Nf::Integer),
            (t!("Coeficientes"), Nf::Integer),
            (t!("1 - SC residual/SC total"), Nf::Auto),
            (t!("R² ajustado"), Nf::Auto),
            (t!("Desv. típica residual"), Nf::Auto),
            (t!("Anchura del intervalo (2·1,96·s)"), Nf::Auto),
            ("AIC", Nf::Auto),
        ],
    );
    let r2 = |f: &FitSummary| 1.0 - f.sse / f.sst;
    let width = |f: &FitSummary| 2.0 * 1.96 * f.sigma;
    let labels: Vec<String> = fits.iter().enumerate().map(|(i, f)| format!("{}. {}", i + 1, if f.kind == "models.anova" { "ANOVA" } else { t!("Regresión") })).collect();
    for (f, l) in fits.iter().zip(&labels) {
        let adjusted = 1.0 - (f.sse / f.df) / (f.sst / (f.n as f64 - 1.0));
        table.push(vec![l.as_str().into(), f.title.as_str().into(), f.model.as_str().into(), f.response.as_str().into(), f.n.into(), f.parameters.into(), r2(f).into(), adjusted.into(), f.sigma.into(), width(f).into(), f.aic.into()]);
    }
    out.tables.push(table);
    let bar = |id: &str, title: &str, values: Vec<f64>| Chart::new(id, title, ChartData::Bar { categories: labels.clone(), series: vec![BarSeries { name: title.into(), values, ..Default::default() }], horizontal: true, stacked: false, markers: vec![], lines: vec![] });
    out.charts = vec![bar("r2", "R²", fits.iter().map(r2).collect()), bar("width", t!("Anchura del intervalo"), fits.iter().map(width).collect())];
    let comparable = fits.iter().all(|f| f.response == fits[0].response);
    let same_rows = fits.iter().all(|f| f.n == fits[0].n);
    let note = |key: &str, name: &str, ok: bool, yes: &str, no: &str| crate::analysis::check(key, name, if ok { Status::Ok } else { Status::Warn }, if ok { yes } else { no });
    out.assumptions = vec![
        note("response", t!("Misma respuesta"), comparable, t!("Todos los modelos explican la misma variable en las mismas unidades."), t!("Los modelos explican respuestas distintas: ni la desviación residual ni la anchura ni el AIC son comparables.")),
        note("rows", t!("Mismas observaciones"), same_rows, t!("Todos los modelos usan el mismo número de observaciones."), t!("Los modelos no usan el mismo número de observaciones: el AIC no es comparable y las demás medidas, solo de forma aproximada.")),
    ];
    if comparable {
        let best = (0..fits.len()).min_by(|a, b| fits[*a].sigma.total_cmp(&fits[*b].sigma)).unwrap_or(0);
        let f = &fits[best];
        out.metrics = vec![Metric::new("best", t!("Menor desviación residual"), labels[best].as_str()), Metric::new("sigma", t!("Desv. típica residual"), f.sigma), Metric::new("width", t!("Anchura del intervalo"), width(f)), Metric::new("r2", "R²", r2(f))];
        out.interpretation.push(tf!("«{}» ({}) da las predicciones más precisas: desviación residual {} e intervalo de anchura {}.", labels[best], f.model, auto(f.sigma), auto(width(f))));
        if same_rows {
            let lowest = (0..fits.len()).min_by(|a, b| fits[*a].aic.total_cmp(&fits[*b].aic)).unwrap_or(0);
            out.interpretation.push(if lowest == best { t!("También tiene el menor AIC, que penaliza el número de coeficientes.").into() } else { tf!("El menor AIC, que penaliza el número de coeficientes, es el de «{}».", labels[lowest]) });
        }
    }
    Ok(out)
}
