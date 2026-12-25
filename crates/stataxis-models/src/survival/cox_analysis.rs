//! Cox regression of a table: tests, proportional hazards, residuals and
//! predicted curves.

use super::cox::{deviance_residual, dot, quantile, quadratic, Curve, Data, Fit, Ties, Transform};
use super::design::{At, Kind, Predictors, Profile, Spec};
use super::{check_confidence, events};
use crate::analysis::{action, check, scatter, smooth};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{auto, num, p_value, pct};
use stataxis_core::{t, tf, AnalysisResult, Band, Cell, Chart, ChartData, LineSeries, Marker, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, RunContext, Section, StatError, Status, Table, Tick};
use stataxis_stats::dist::{chi2_sf, norm_two_sided};
use stataxis_stats::quality::life::powers;
use std::collections::BTreeMap;

const KIND: &str = "quality.cox";
/// Rows after cutting them at the event times.
const MAX_ROWS: usize = 3_000_000;

fn default_confidence() -> f64 {
    0.95
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimeFunction {
    #[default]
    Log,
    Linear,
}
impl TimeFunction {
    fn of(self, t: f64) -> f64 {
        match self {
            Self::Log => if t > 0.0 { t.ln() } else { 0.0 },
            Self::Linear => t,
        }
    }
    fn name(self, term: &str) -> String {
        match self {
            Self::Log => format!("{term}:ln(t)"),
            Self::Linear => format!("{term}:t"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CoxParams {
    /// Tiempo hasta el evento o hasta el final de la observación.
    pub time: String,
    /// Tiempo en el que cada fila empieza a observarse, para entradas tardías y covariables que cambian; vacío si todas empiezan en el origen.
    #[serde(default)]
    pub entry: Option<String>,
    /// Columna que indica si hubo evento; vacía si todas las filas lo tuvieron.
    #[serde(default)]
    pub status: Option<String>,
    /// Valor de esa columna que significa evento; el resto son censuras.
    #[serde(default)]
    pub failed: Option<String>,
    pub covariates: Vec<String>,
    /// Covariables numéricas que se tratan como categorías.
    #[serde(default)]
    pub categorical: Vec<String>,
    /// Nivel de referencia de cada covariable categórica; el primero si falta.
    #[serde(default)]
    pub references: BTreeMap<String, String>,
    /// Interacciones, como `edad:tratamiento`. Admiten las columnas de los estratos.
    #[serde(default)]
    pub interactions: Vec<String>,
    /// Columnas cuyas combinaciones tienen cada una su propio riesgo basal.
    #[serde(default)]
    pub strata: Vec<String>,
    /// Identificador del sujeto, si puede ocupar varias filas.
    #[serde(default)]
    pub id: Option<String>,
    /// Errores típicos robustos, agrupados por el identificador.
    #[serde(default)]
    pub robust: bool,
    #[serde(default)]
    pub ties: Ties,
    /// Función del tiempo en el contraste de riesgos proporcionales.
    #[serde(default)]
    pub transform: Transform,
    /// Covariables cuyo efecto puede cambiar con el tiempo.
    #[serde(default)]
    pub time_varying: Vec<String>,
    #[serde(default)]
    pub time_function: TimeFunction,
    /// Perfiles cuya supervivencia se predice; sin ninguno, el de referencia.
    #[serde(default)]
    pub profiles: Vec<Profile>,
    /// Tiempos en los que se calcula la supervivencia; vacío para los cuartiles de los eventos.
    #[serde(default)]
    pub times: Vec<f64>,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
}

struct Term {
    name: String,
    /// Position among the terms of the design.
    base: usize,
    timed: bool,
}

struct Coefficient {
    name: String,
    term: usize,
    /// Column of the design.
    column: usize,
    timed: bool,
}

/// A model ready to be read: its rows, its coefficients and its fit.
struct Model {
    design: Predictors,
    center: Vec<f64>,
    terms: Vec<Term>,
    coefficients: Vec<Coefficient>,
    dropped: Vec<String>,
    strata: Vec<String>,
    /// Levels of the strata that appear in interactions, for each stratum.
    absorbed: Vec<Vec<(usize, usize)>>,
    /// Rows of the table.
    rows: Vec<usize>,
    time: Vec<f64>,
    event: Vec<bool>,
    subject: Vec<usize>,
    subjects: Vec<String>,
    data: Data,
    fit: Fit,
    covariance: Vec<Vec<f64>>,
    /// Residuals of each row of the table.
    martingale: Vec<f64>,
    score: Vec<Vec<f64>>,
}

/// The column, unless it is empty.
fn some(name: &Option<String>) -> Option<&String> {
    name.as_ref().filter(|n| !n.is_empty())
}

fn build(table: &Table, p: &CoxParams, ctx: &RunContext) -> Result<Model> {
    check_confidence(p.confidence)?;
    if p.covariates.is_empty() {
        return Err(StatError::invalid(t!("Elige al menos una covariable. Sin ellas, usa la curva de Kaplan-Meier.")));
    }
    let time = table.numeric(&p.time)?;
    let entry = some(&p.entry).map(|e| table.numeric(e)).transpose()?;
    let state = events(table, p.status.as_ref(), p.failed.as_ref())?;
    let strata = p.strata.iter().map(|s| table.factor(s)).collect::<Result<Vec<_>>>()?;
    let subject = some(&p.id).map(|i| table.factor(i)).transpose()?;
    let absorbed: Vec<String> = p.strata.iter().filter(|s| p.interactions.iter().any(|i| i.split(':').any(|n| n.trim() == **s))).cloned().collect();
    if let Some(s) = p.strata.iter().find(|s| p.covariates.contains(s)) {
        return Err(StatError::invalid(tf!("«{}» no puede ser covariable y estrato a la vez.", s)));
    }
    for (name, role) in [(Some(&p.time), t!("la duración")), (some(&p.entry), t!("la entrada")), (some(&p.status), t!("el estado"))] {
        if let Some(n) = name.filter(|n| p.covariates.contains(n) || p.strata.contains(n)) {
            return Err(StatError::invalid(tf!("«{}» ya es {}: no puede explicar el riesgo.", n, role)));
        }
    }
    let changes = BTreeMap::new();
    let mut design = Predictors::new(table, &Spec { covariates: &p.covariates, categorical: &p.categorical, references: &p.references, interactions: &p.interactions, changes: &changes, absorbed: &absorbed })?;
    let rows: Vec<usize> = (0..table.n_rows())
        .filter(|i| time[*i].is_finite() && state[*i].is_some() && entry.is_none_or(|e| e[*i].is_finite()) && design.complete(*i) && strata.iter().all(|s| s.codes[*i].is_some()) && subject.as_ref().is_none_or(|s| s.codes[*i].is_some()))
        .collect();
    let event: Vec<bool> = rows.iter().map(|i| state[*i] == Some(true)).collect();
    let count = event.iter().filter(|e| **e).count();
    if count < 2 {
        return Err(StatError::invalid(tf!("Hay {} eventos en las filas completas: hacen falta al menos 2.", count)));
    }
    if let Some(i) = rows.iter().find(|i| time[**i] < 0.0 && entry.is_none()) {
        return Err(StatError::invalid(tf!("«{}» tiene el tiempo negativo {}.", p.time, auto(time[*i]))));
    }
    if let Some(e) = entry {
        let wrong = rows.iter().filter(|i| e[**i] >= time[**i]).count();
        if wrong > 0 {
            return Err(StatError::invalid(tf!("Filas cuya salida no es posterior a su entrada: {}. Corrígelas o exclúyelas con el filtro.", wrong)));
        }
    }
    design.keep(&rows)?;
    // Subjects by their identifier; otherwise each row is one.
    let (codes, subjects): (Vec<usize>, Vec<String>) = match &subject {
        Some(f) => {
            let used: Vec<usize> = rows.iter().filter_map(|i| f.codes[*i]).collect();
            let mut known = used.clone();
            known.sort_unstable();
            known.dedup();
            (used.iter().map(|c| known.partition_point(|k| k < c)).collect(), known.iter().map(|k| f.levels[*k].clone()).collect())
        }
        None => ((0..rows.len()).collect(), rows.iter().map(|r| table.row_number(*r).to_string()).collect()),
    };
    if subject.is_some() && entry.is_some() {
        let mut order: Vec<usize> = (0..rows.len()).collect();
        let e = entry.unwrap_or(time);
        order.sort_by(|a, b| codes[*a].cmp(&codes[*b]).then(e[rows[*a]].total_cmp(&e[rows[*b]])));
        if let Some(w) = order.windows(2).find(|w| codes[w[0]] == codes[w[1]] && e[rows[w[1]]] < time[rows[w[0]]]) {
            return Err(StatError::invalid(tf!("El sujeto {} tiene filas que se solapan en el tiempo.", subjects[codes[w[0]]])));
        }
    }
    // Every combination of the columns of strata that appears.
    let keys: Vec<Vec<usize>> = rows.iter().map(|i| strata.iter().filter_map(|s| s.codes[*i]).collect()).collect();
    let mut found = keys.clone();
    found.sort();
    found.dedup();
    if found.len() * 2 > rows.len() && found.len() > 1 {
        return Err(StatError::invalid(t!("Casi todos los estratos tienen una sola fila: elige columnas con menos categorías.")));
    }
    let stratum: Vec<usize> = keys.iter().map(|k| found.partition_point(|f| f < k)).collect();
    let names = found.iter().map(|k| k.iter().zip(&strata).zip(&p.strata).map(|((c, s), n)| format!("{n} = {}", s.levels[*c])).collect::<Vec<_>>().join(", ")).collect();
    let levels = found
        .iter()
        .map(|k| {
            absorbed
                .iter()
                .filter_map(|a| {
                    let (c, s) = (design.covariates.iter().position(|c| c.name == *a)?, p.strata.iter().position(|s| s == a)?);
                    let Kind::Factor { levels, .. } = &design.covariates[c].kind else { return None };
                    Some((c, levels.iter().position(|l| *l == strata[s].levels[k[s]])?))
                })
                .collect()
        })
        .collect();

    // Columns of the model and those that change with time.
    let center = design.row(&design.center());
    let mut terms: Vec<Term> = (0..design.terms.len()).map(|k| Term { name: design.term(k), base: k, timed: false }).collect();
    let mut coefficients: Vec<Coefficient> = design.columns.iter().enumerate().map(|(j, c)| Coefficient { name: c.name.clone(), term: c.term, column: j, timed: false }).collect();
    for name in &p.time_varying {
        let k = p.covariates.iter().position(|c| c == name).ok_or_else(|| StatError::invalid(tf!("«{}» debe estar entre las covariables para que su efecto cambie con el tiempo.", name)))?;
        if terms.iter().any(|t| t.timed && t.base == k) {
            continue;
        }
        coefficients.extend(design.columns.iter().enumerate().filter(|(_, c)| c.term == k).map(|(j, c)| Coefficient { name: p.time_function.name(&c.name), term: terms.len(), column: j, timed: true }));
        terms.push(Term { name: p.time_function.name(name), base: k, timed: true });
    }
    let n = rows.len();
    let m = design.matrix();
    let q = m.len();
    let mut data = Data {
        start: rows.iter().map(|i| entry.map_or(f64::NEG_INFINITY, |e| e[*i])).collect(),
        stop: rows.iter().map(|i| time[*i]).collect(),
        event: event.clone(),
        stratum,
        x: (0..n).flat_map(|i| m.iter().zip(&center).map(move |(c, a)| c[i] - a)).collect(),
        p: q,
        owner: (0..n).collect(),
        ties: p.ties,
    };
    if coefficients.len() > q {
        if p.time_function == TimeFunction::Log && data.stop.iter().zip(&event).any(|(t, e)| *e && *t <= 0.0) {
            return Err(StatError::invalid(t!("Hay eventos en el tiempo 0 o antes: no se puede usar su logaritmo.")));
        }
        data = data.split(MAX_ROWS).ok_or_else(|| StatError::invalid(t!("Hay demasiados sujetos y tiempos de evento distintos para un efecto que cambia con el tiempo. Redondea los tiempos o filtra las filas.")))?;
        data.x = (0..data.n())
            .flat_map(|i| {
                let (x, g) = (data.row(i), p.time_function.of(data.stop[i]));
                coefficients.iter().map(move |c| if c.timed { x[c.column] * g } else { x[c.column] })
            })
            .collect();
        data.p = coefficients.len();
    }
    let keep = data.independent();
    let mut dropped = vec![];
    if keep.len() < data.p {
        dropped = (0..data.p).filter(|j| !keep.contains(j)).map(|j| coefficients[j].name.clone()).collect();
        data = data.select(&keep);
        coefficients = coefficients.into_iter().enumerate().filter(|(j, _)| keep.contains(j)).map(|(_, c)| c).collect();
    }
    if coefficients.is_empty() {
        return Err(StatError::invalid(t!("Ninguna covariable varía entre los sujetos en riesgo: no hay nada que estimar.")));
    }
    let fit = data.fit(ctx)?;
    let (m, l) = data.residuals(&fit);
    let mut martingale = vec![0.0; n];
    m.iter().zip(&data.owner).for_each(|(m, o)| martingale[*o] += m);
    let score = data.collapse(&l, &(0..n).collect::<Vec<_>>());
    let covariance = if p.robust {
        let by_subject = data.collapse(&l, &codes);
        let change: Vec<Vec<f64>> = by_subject.iter().map(|s| super::cox::times(&fit.covariance, s)).collect();
        let k = data.p;
        (0..k).map(|a| (0..k).map(|b| change.iter().map(|c| c[a] * c[b]).sum()).collect()).collect()
    } else {
        fit.covariance.clone()
    };
    let time = rows.iter().map(|i| time[*i]).collect();
    Ok(Model { design, center, terms, coefficients, dropped, strata: names, absorbed: levels, rows, time, event, subject: codes, subjects, data, fit, covariance, martingale, score })
}

impl Model {
    /// Covariates of a point at a time, as the model reads them.
    fn row(&self, point: &[At], f: TimeFunction, time: f64) -> Vec<f64> {
        let x = self.design.row(point);
        self.coefficients.iter().map(|c| (x[c.column] - self.center[c.column]) * if c.timed { f.of(time) } else { 1.0 }).collect()
    }
    /// The point with the levels of a stratum.
    fn within(&self, point: &[At], stratum: usize) -> Vec<At> {
        let mut out = point.to_vec();
        for (c, l) in &self.absorbed[stratum] {
            out[*c] = At::Level(*l);
        }
        out
    }
    fn of_term(&self, k: usize) -> Vec<usize> {
        (0..self.coefficients.len()).filter(|j| self.coefficients[*j].term == k).collect()
    }
    /// Linear predictor of each row at the end of its observation.
    fn predictor(&self) -> Vec<f64> {
        let mut out = vec![0.0; self.rows.len()];
        self.fit.eta.iter().zip(&self.data.owner).for_each(|(e, o)| out[*o] = *e);
        out
    }
    fn deviance(&self) -> Vec<f64> {
        self.martingale.iter().zip(&self.event).map(|(m, e)| deviance_residual(*m, f64::from(u8::from(*e)))).collect()
    }
    /// Displacement of the likelihood when a row is left out.
    fn influence(&self) -> Vec<f64> {
        self.score.iter().map(|s| quadratic(&self.fit.covariance, s)).collect()
    }
    /// Log-likelihood without some coefficients.
    fn without(&self, k: &[usize], ctx: &RunContext) -> Result<f64> {
        let keep: Vec<usize> = (0..self.data.p).filter(|j| !k.contains(j)).collect();
        if keep.is_empty() { Ok(self.fit.null) } else { Ok(self.data.select(&keep).fit(ctx)?.log_likelihood) }
    }
    fn holds(&self, big: usize, small: usize) -> bool {
        let (a, b) = (&self.terms[big], &self.terms[small]);
        let (x, y) = (&self.design.terms[a.base], &self.design.terms[b.base]);
        big != small && y.iter().all(|c| x.contains(c)) && (x.len() > y.len() || (a.timed && !b.timed))
    }
}

/// Columns that `F9` writes: rows and values.
pub fn fitted(table: &Table, p: &CoxParams, ctx: &RunContext) -> Result<(Vec<usize>, Vec<Vec<f64>>)> {
    let m = build(table, p, ctx)?;
    let lp = m.predictor();
    let risk = lp.iter().map(|v| v.exp()).collect();
    let (deviance, influence) = (m.deviance(), m.influence());
    Ok((m.rows, vec![lp, risk, m.martingale, deviance, influence]))
}

/// Coefficient whose maximum is at infinity, with its sign.
fn endless(sign: f64) -> Cell {
    if sign > 0.0 { "+∞" } else { "−∞" }.into()
}

/// Ratio of hazards with its interval.
fn ratio(b: f64, se: f64, z: f64) -> [f64; 3] {
    [b.exp(), (b - z * se).exp(), (b + z * se).exp()]
}

/// Steps of a curve between the origin and the end of the observation.
fn steps(c: &Curve, z: f64, origin: f64, end: f64) -> (Vec<f64>, [Vec<f64>; 3]) {
    let mut x = vec![origin];
    let mut y = [vec![100.0], vec![100.0], vec![100.0]];
    for (k, t) in c.time.iter().enumerate() {
        x.push(*t);
        c.at(k, z).iter().zip(&mut y).for_each(|(v, y)| y.push(100.0 * v));
    }
    if end > x[x.len() - 1] {
        x.push(end);
        y.iter_mut().for_each(|y| y.push(y[y.len() - 1]));
    }
    (x, y)
}

/// Doubles the points so that a band follows the steps.
pub(crate) fn corners(x: &[f64], y: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let mut out = (vec![x[0]], vec![y[0]]);
    for i in 1..x.len() {
        out.0.extend([x[i], x[i]]);
        out.1.extend([y[i - 1], y[i]]);
    }
    out
}

/// Hazard ratios, or any other ratio, with their intervals over a
/// logarithmic axis: one row for each, from top to bottom.
pub(crate) fn forest(id: &str, title: &str, label: &str, level: &str, rows: &[(String, [f64; 3])]) -> Option<Chart> {
    let rows: Vec<&(String, [f64; 3])> = rows.iter().filter(|r| r.1.iter().all(|v| v.is_finite() && *v > 1e-12 && *v < 1e12)).collect();
    if rows.is_empty() {
        return None;
    }
    let n = rows.len();
    let at = |i: usize| (n - i) as f64;
    let (mut x, mut y) = (vec![], vec![]);
    for (i, r) in rows.iter().enumerate() {
        x.extend([r.1[1].log10(), r.1[2].log10(), f64::NAN]);
        y.extend([at(i), at(i), f64::NAN]);
    }
    let point: Vec<f64> = rows.iter().map(|r| r.1[0].log10()).collect();
    let (lo, hi) = x.iter().filter(|v| v.is_finite()).fold((0.0f64, 0.0f64), |a, v| (a.0.min(*v), a.1.max(*v)));
    let pad = 0.06 * (hi - lo).max(0.05);
    let line = LineSeries { name: level.into(), x, y, ..LineSeries::default() };
    let names = rows.iter().map(|r| format!("{}: {} ({} – {})", r.0, num(r.1[0], 3), num(r.1[1], 3), num(r.1[2], 3))).collect();
    let mut c = Chart::new(id, title, scatter(vec![PointSet::new(label, &point, &(0..n).map(at).collect::<Vec<_>>()).labelled(names)], vec![line], vec![], vec![Marker::x(0.0, "")])).labels(label, "");
    c.x_ticks = powers((lo - pad, hi + pad));
    c.y_ticks = rows.iter().enumerate().rev().map(|(i, r)| Tick { value: at(i), label: r.0.clone() }).collect();
    Some(c)
}

pub fn cox(table: &Table, p: &CoxParams, ctx: &RunContext) -> Result<AnalysisResult> {
    let m = build(table, p, ctx)?;
    let f = &m.fit;
    let z = quantile(p.confidence);
    let level = pct(p.confidence, 0);
    let se: Vec<f64> = (0..f.beta.len()).map(|j| m.covariance[j][j].sqrt()).collect();
    let (n, k) = (m.rows.len(), f.beta.len());
    let count = m.data.events();
    let mut out = AnalysisResult::new(Module::Stats, tf!("Regresión de Cox · {}", p.time));
    out.subtitle = m.terms.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(" + ");
    if !p.strata.is_empty() {
        out.subtitle.push_str(&tf!(" · estratos: {}", p.strata.join(", ")));
    }

    // Tests of the whole model.
    let every: Vec<usize> = (0..k).collect();
    let lr = f.likelihood_ratio().max(0.0);
    let p_lr = chi2_sf(lr, f.df());
    let concordance = m.data.concordance(f, &m.subject);
    out.metrics = vec![
        Metric::new("concordance", t!("Concordancia (C)"), concordance.map(|c| c.0)),
        Metric::new("likelihood_ratio", t!("Razón de verosimilitudes (χ²)"), lr),
        Metric::new("p_value", t!("Valor p"), p_lr).format(Nf::PValue).tone(if p_lr < 0.05 { Status::Ok } else { Status::Warn }),
        Metric::new("aic", "AIC", f.aic()),
        Metric::new("events", t!("Eventos"), count).format(Nf::Integer),
        Metric::new("subjects", t!("Sujetos"), m.subjects.len()).format(Nf::Integer),
    ];
    if some(&p.id).is_some() && m.subjects.len() < n {
        out.metrics.push(Metric::new("rows", t!("Filas"), n).format(Nf::Integer));
    }

    if m.subjects.len() < n && some(&p.entry).is_none() && !p.robust {
        let mut c = check("repeated", t!("Filas independientes"), Status::Warn, tf!("«{}» se repite y todas las filas empiezan en el origen: las del mismo valor no son independientes y los errores típicos salen demasiado pequeños. Usa errores robustos, o indica la entrada en observación si son periodos de un mismo sujeto.", p.id.as_deref().unwrap_or_default()));
        c.action = action(t!("Usar errores robustos"), KIND, json!({ "robust": true }));
        out.assumptions.push(c);
    }

    // Coefficients.
    let (low, high) = (tf!("IC {} inf.", level), tf!("IC {} sup.", level));
    let mut head = vec![(t!("Término"), Nf::Auto), (t!("Coeficiente"), Nf::Auto), (if p.robust { t!("Error est. robusto") } else { t!("Error est.") }, Nf::Auto), ("z", Nf::Auto), (t!("Valor p"), Nf::PValue), (t!("Razón de riesgos"), Nf::Auto), (low.as_str(), Nf::Auto), (high.as_str(), Nf::Auto)];
    if p.robust {
        head.insert(2, (t!("Error est. del modelo"), Nf::Auto));
    }
    let mut coefficients = ResultTable::new("coefficients", t!("Coeficientes y razones de riesgos"), &head);
    let mut drawn = vec![];
    for j in 0..k {
        let name = m.coefficients[j].name.as_str();
        let mut row: Vec<Cell> = match f.infinite[j] {
            Some(s) => vec![name.into(), endless(s), Cell::Null, Cell::Null, Cell::Null, if s > 0.0 { "∞".into() } else { 0.0.into() }, Cell::Null, Cell::Null],
            None => {
                let r = ratio(f.beta[j], se[j], z);
                drawn.push((name.to_string(), r));
                vec![name.into(), f.beta[j].into(), se[j].into(), (f.beta[j] / se[j]).into(), norm_two_sided(f.beta[j] / se[j]).into(), r[0].into(), r[1].into(), r[2].into()]
            }
        };
        if p.robust {
            row.insert(2, f.infinite[j].map_or(f.covariance[j][j].sqrt().into(), |_| Cell::Null));
        }
        coefficients.push(row);
    }
    out.tables.push(coefficients);
    out.charts.extend(forest("forest", t!("Razones de riesgos"), t!("Razón de riesgos"), &tf!("IC {}", level), &drawn));

    let mut tests = ResultTable::new("tests", t!("Contrastes del modelo completo"), &[(t!("Contraste"), Nf::Auto), ("χ²", Nf::Auto), (t!("Grados de libertad"), Nf::Integer), (t!("Valor p"), Nf::PValue)]);
    tests.push(vec![t!("Razón de verosimilitudes").into(), lr.into(), k.into(), p_lr.into()]);
    let wald = f.wald(&m.covariance, &every);
    tests.push(vec![t!("Wald").into(), wald.map(|w| w.0).into(), k.into(), wald.map(|w| w.1).into()]);
    tests.push(vec![t!("Puntuación").into(), f.score.into(), k.into(), chi2_sf(f.score, f.df()).into()]);
    out.tables.push(tests);

    // Every term within the model without the interactions that contain it.
    let mut by_term = ResultTable::new("terms", t!("Contraste de cada término (razón de verosimilitudes)"), &[(t!("Término"), Nf::Auto), ("χ²", Nf::Auto), (t!("Grados de libertad"), Nf::Integer), (t!("Valor p"), Nf::PValue)]);
    if m.terms.len() > 1 {
        for (i, term) in m.terms.iter().enumerate() {
            ctx.check()?;
            let own = m.of_term(i);
            if own.is_empty() {
                continue;
            }
            let above: Vec<usize> = (0..m.terms.len()).filter(|b| m.holds(*b, i)).flat_map(|b| m.of_term(b)).collect();
            let full = if above.is_empty() { f.log_likelihood } else { m.without(&above, ctx)? };
            let rest = m.without(&above.iter().chain(&own).copied().collect::<Vec<_>>(), ctx)?;
            let chi = (2.0 * (full - rest)).max(0.0);
            by_term.push(vec![term.name.as_str().into(), chi.into(), own.len().into(), chi2_sf(chi, own.len() as f64).into()]);
        }
        out.tables.push(by_term.clone());
    }

    out.interpretation.push(if p_lr < 0.05 { tf!("Con {} eventos en {} sujetos, las covariables explican parte del riesgo (razón de verosimilitudes, {}).", count, m.subjects.len(), p_value(p_lr)) } else { tf!("Con {} eventos en {} sujetos, las covariables no mejoran de forma significativa al modelo sin ellas (razón de verosimilitudes, {}).", count, m.subjects.len(), p_value(p_lr)) });
    effects(&mut out, p, &m, &se, z);
    if let Some((c, e)) = concordance {
        out.interpretation.push(tf!("Concordancia {} (IC {}: {} a {}): proporción de parejas comparables en las que sufre antes el evento quien tenía más riesgo previsto; 0,5 equivale al azar.", num(c, 3), level, num((c - z * e).max(0.0), 3), num((c + z * e).min(1.0), 3)));
    }
    cautions(&mut out, p, &m);
    proportional(&mut out, p, &m)?;
    curves(&mut out, p, &m, z, &level)?;
    residuals(&mut out, table, p, &m);
    if !p.time_varying.is_empty() {
        changing(&mut out, p, &m, z, &level);
    }
    let omitted = table.n_rows() - n;
    if omitted > 0 {
        out.interpretation.push(tf!("Filas sin algún dato que no entran en el modelo: {}.", omitted));
    }
    out.payload = json!({ "iterations": f.iterations, "ties": p.ties, "transform": p.transform });
    Ok(out)
}

/// What each significant coefficient means.
fn effects(out: &mut AnalysisResult, p: &CoxParams, m: &Model, se: &[f64], z: f64) {
    let f = &m.fit;
    let alpha = 1.0 - p.confidence;
    let mut said = 0;
    for (j, c) in m.coefficients.iter().enumerate() {
        let column = &m.design.columns[c.column];
        let involved = (0..m.terms.len()).any(|b| m.holds(b, c.term));
        if f.infinite[j].is_some() || norm_two_sided(f.beta[j] / se[j]) >= alpha || said >= 6 {
            continue;
        }
        if column.parts.len() > 1 || c.timed {
            continue;
        }
        said += 1;
        let r = ratio(f.beta[j], se[j], z).map(|v| num(v, 3));
        let (cov, level) = column.parts[0];
        let text = match (&m.design.covariates[cov].kind, level) {
            (Kind::Factor { levels, .. }, Some(l)) => tf!("El riesgo con {} = {} es {} veces el de {} (IC de {} a {}), a igualdad del resto.", m.design.covariates[cov].name, levels[l], r[0], levels[0], r[1], r[2]),
            _ => tf!("Cada unidad más de {} multiplica el riesgo por {} (IC de {} a {}), a igualdad del resto.", c.name, r[0], r[1], r[2]),
        };
        out.interpretation.push(if involved { format!("{text} {}", t!("Este valor depende de las variables con las que interactúa: corresponde a su valor cero o de referencia.")) } else { text });
    }
}

/// Few events, separation, columns without information and ties.
fn cautions(out: &mut AnalysisResult, p: &CoxParams, m: &Model) {
    let f = &m.fit;
    let count = m.data.events() as f64;
    let ratio = count / f.df();
    let mut c = check(
        "events_per_variable",
        t!("Eventos por coeficiente"),
        if ratio < 5.0 { Status::Violated } else if ratio < 10.0 { Status::Warn } else { Status::Ok },
        if ratio < 5.0 {
            tf!("Solo hay {} eventos por coeficiente: las estimaciones son inestables y tienden a exagerarse. Quita covariables o agrupa categorías; lo habitual es pedir 10.", num(ratio, 1))
        } else if ratio < 10.0 {
            tf!("Hay {} eventos por coeficiente; por debajo de 10 los intervalos y los contrastes son menos fiables.", num(ratio, 1))
        } else {
            tf!("Hay {} eventos por coeficiente.", num(ratio, 1))
        },
    );
    c.statistic = Some(ratio);
    out.assumptions.push(c);

    // Events of each category, which explain most of the separations.
    let mut table = ResultTable::new("levels", t!("Eventos de cada categoría"), &[(t!("Variable"), Nf::Auto), (t!("Categoría"), Nf::Auto), (t!("Filas"), Nf::Integer), (t!("Eventos"), Nf::Integer)]).section(Section::Diagnostics);
    let mut empty = vec![];
    for (i, c) in m.design.covariates.iter().enumerate().take(p.covariates.len()) {
        if let Kind::Factor { codes, levels } = &c.kind {
            let e: Vec<usize> = (0..levels.len()).map(|l| codes.iter().zip(&m.event).filter(|(c, e)| **c == Some(l) && **e).count()).collect();
            for (l, name) in levels.iter().enumerate() {
                let label = if l == 0 { tf!("{} (referencia)", name) } else { name.clone() };
                table.push(vec![c.name.as_str().into(), label.into(), codes.iter().filter(|c| **c == Some(l)).count().into(), e[l].into()]);
            }
            if e[0] == 0 {
                let most = (0..e.len()).max_by_key(|l| (e[*l], usize::MAX - l)).unwrap_or(0);
                empty.push((i, c.name.clone(), levels[0].clone(), levels[most].clone()));
            }
        }
    }
    if !table.rows.is_empty() {
        out.tables.push(table);
    }
    let endless: Vec<usize> = (0..f.beta.len()).filter(|j| f.infinite[*j].is_some()).collect();
    if !endless.is_empty() {
        let names = endless.iter().map(|j| m.coefficients[*j].name.as_str()).collect::<Vec<_>>().join(", ");
        let guilty = empty.iter().find(|(i, ..)| endless.iter().any(|j| m.design.columns[m.coefficients[*j].column].parts.iter().any(|p| p.0 == *i)));
        let mut c = check("separation", t!("Separación"), Status::Violated, match guilty {
            Some((_, name, reference, _)) => tf!("La categoría de referencia de «{}» ({}) no tiene ningún evento, así que las razones de riesgos frente a ella no tienen un valor finito: {}. Elige otra referencia.", name, reference, names),
            None => tf!("Los datos separan por completo los eventos según {}: el coeficiente crece sin límite y no hay error típico ni intervalo de Wald. La razón de verosimilitudes sigue siendo válida. Agrupa categorías o quita la variable.", names),
        });
        if let Some((_, name, _, other)) = guilty {
            let mut references = p.references.clone();
            references.insert(name.clone(), other.clone());
            c.action = action(&tf!("Usar «{}» como referencia", other), KIND, json!({ "references": references }));
        }
        out.assumptions.push(c);
    }
    if !m.dropped.is_empty() {
        out.assumptions.push(check("aliased", t!("Términos sin información propia"), Status::Warn, tf!("Se han quitado porque son una combinación de los demás o no varían entre los sujetos en riesgo: {}.", m.dropped.join(", "))));
    }
    let tied: usize = f.moments.iter().map(|k| k.deaths.len()).filter(|d| *d > 1).sum();
    if p.ties == Ties::Breslow && tied as f64 > 0.1 * count {
        let mut c = check("ties", t!("Eventos empatados"), Status::Warn, tf!("El {} de los eventos comparte su tiempo con otros. Con tantos empates, la aproximación de Breslow acerca los coeficientes a cero; la de Efron es más exacta.", pct(tied as f64 / count, 0)));
        c.action = action(t!("Usar Efron"), KIND, json!({ "ties": "efron" }));
        out.assumptions.push(c);
    }
}

/// Score tests of proportional hazards with the plots of the residuals.
fn proportional(out: &mut AnalysisResult, p: &CoxParams, m: &Model) -> Result<()> {
    let f = &m.fit;
    let g = p.transform.values(&m.data, f)?;
    let shown: Vec<usize> = (0..m.terms.len()).filter(|k| !m.of_term(*k).is_empty()).collect();
    let mut groups: Vec<Vec<usize>> = shown.iter().map(|k| m.of_term(*k)).collect();
    groups.push((0..f.beta.len()).collect());
    let mut chi = m.data.proportionality(f, &g, &groups);
    // Without a finite coefficient there is nothing to test.
    for (c, k) in chi.iter_mut().zip(&groups) {
        if k.iter().any(|j| f.infinite[*j].is_some()) {
            *c = None;
        }
    }
    let (function, name) = match p.transform {
        Transform::Km => ("1 − KM(t⁻)", t!("uno menos Kaplan-Meier")),
        Transform::Identity => ("t", t!("el tiempo")),
        Transform::Rank => (t!("rango(t)"), t!("el rango del tiempo")),
        Transform::Log => ("ln(t)", t!("el logaritmo del tiempo")),
    };
    let mut table = ResultTable::new("proportional", &tf!("Riesgos proporcionales: residuos de Schoenfeld con g(t) = {}", function), &[(t!("Término"), Nf::Auto), ("χ²", Nf::Auto), (t!("Grados de libertad"), Nf::Integer), (t!("Valor p"), Nf::PValue)]).section(Section::Diagnostics);
    let names = shown.iter().map(|k| m.terms[*k].name.clone()).chain([t!("Global").to_string()]);
    let pv: Vec<f64> = chi.iter().zip(&groups).map(|(c, k)| c.map_or(f64::NAN, |c| chi2_sf(c, k.len() as f64))).collect();
    for (((name, c), k), v) in names.zip(&chi).zip(&groups).zip(&pv) {
        table.push(vec![name.into(), (*c).into(), k.len().into(), (*v).into()]);
    }
    table.strong = vec![table.rows.len() - 1];
    out.tables.push(table);
    let definition = tf!("Contraste de puntuación de Grambsch y Therneau: añade a cada término su producto por {} y comprueba si mejora el modelo.", name);
    let (global, overall) = (chi[shown.len()], pv[shown.len()]);
    let bad: Vec<usize> = (0..shown.len()).filter(|i| pv[*i] < 0.05).collect();
    let mut c = check(
        "proportional",
        t!("Riesgos proporcionales"),
        if overall < 0.05 || !bad.is_empty() { Status::Violated } else { Status::Ok },
        if overall.is_nan() {
            tf!("No hay contraste global porque algún coeficiente no es finito. {}", definition)
        } else if overall < 0.05 {
            tf!("El efecto de alguna covariable cambia con el tiempo ({} global). {}", p_value(overall), definition)
        } else if !bad.is_empty() {
            tf!("El contraste global no lo rechaza ({}), pero sí el de algún término. {}", p_value(overall), definition)
        } else {
            tf!("No hay indicios de que los efectos cambien con el tiempo ({} global). {}", p_value(overall), definition)
        },
    );
    c.statistic = global;
    c.p_value = Some(overall).filter(|v| v.is_finite());
    out.assumptions.push(c);
    for i in bad.into_iter().take(4) {
        let term = &m.terms[shown[i]];
        let mut c = check(&format!("proportional_{}", term.name), &tf!("Riesgo proporcional de {}", term.name), Status::Violated, String::new());
        c.statistic = chi[i];
        c.p_value = Some(pv[i]);
        let members = &m.design.terms[term.base];
        let plain = members.len() == 1 && !term.timed;
        let used = p.interactions.iter().any(|x| x.split(':').any(|n| n.trim() == term.name));
        c.explanation = if plain && m.design.is_factor(&term.name) {
            if !used {
                let covariates: Vec<&String> = p.covariates.iter().filter(|n| **n != term.name).collect();
                let strata: Vec<&String> = p.strata.iter().chain([&term.name]).collect();
                if !covariates.is_empty() {
                    c.action = action(&tf!("Estratificar por {}", term.name), KIND, json!({ "covariates": covariates, "strata": strata, "categorical": p.categorical.iter().filter(|n| **n != term.name).collect::<Vec<_>>(), "time_varying": p.time_varying.iter().filter(|n| **n != term.name).collect::<Vec<_>>(), "profiles": without(&p.profiles, &term.name) }));
                }
            }
            if c.action.is_none() {
                c.action = action(&tf!("Añadir {} × tiempo", term.name), KIND, json!({ "time_varying": p.time_varying.iter().chain([&term.name]).collect::<Vec<_>>() }));
            }
            tf!("La razón de riesgos de {} no es constante. Al estratificar, cada categoría tiene su propio riesgo basal, aunque deja de estimarse su efecto; una interacción con el tiempo lo estima en cada momento.", term.name)
        } else if plain && !p.time_varying.contains(&term.name) {
            c.action = action(&tf!("Añadir {} × tiempo", term.name), KIND, json!({ "time_varying": p.time_varying.iter().chain([&term.name]).collect::<Vec<_>>() }));
            tf!("El efecto de {} no es constante. Una interacción con el tiempo estima cómo cambia; otra opción es estratificar por la variable dividida en intervalos.", term.name)
        } else if term.timed {
            t!("El efecto tampoco cambia con la función del tiempo elegida: prueba la otra forma o divide el seguimiento en periodos.").to_string()
        } else {
            tf!("El efecto de {} sigue cambiando con el tiempo: estratifica por una de sus variables o divide el seguimiento en periodos.", term.name)
        };
        out.assumptions.push(c);
    }
    // Scaled residuals: their mean is the coefficient.
    let r = m.data.schoenfeld(f);
    let x: Vec<f64> = r.iter().map(|r| f.moments[r.0].time).collect();
    for (j, c) in m.coefficients.iter().enumerate().filter(|(j, _)| f.infinite[*j].is_none()).take(8) {
        let y: Vec<f64> = r.iter().map(|r| f.beta[j] + m.data.events() as f64 * dot(&f.covariance[j], &r.1)).collect();
        let lines = if x.len() >= 6 { vec![smooth(&x, &y)] } else { vec![] };
        out.charts.push(Chart::new(&format!("schoenfeld_{j}"), tf!("Residuos de Schoenfeld de {}", c.name), scatter(vec![PointSet::new(t!("Eventos"), &x, &y)], lines, vec![], vec![Marker::y(f.beta[j], t!("coeficiente"))])).labels(&p.time, &tf!("β(t) de {}", c.name)).section(Section::Diagnostics));
    }
    Ok(())
}

/// Profiles that no longer give a value to a covariate.
fn without(profiles: &[Profile], name: &str) -> Vec<Profile> {
    profiles.iter().map(|q| Profile { name: q.name.clone(), values: q.values.iter().filter(|(k, _)| *k != name).map(|(k, v)| (k.clone(), v.clone())).collect() }).collect()
}

/// Baseline and predicted survival.
fn curves(out: &mut AnalysisResult, p: &CoxParams, m: &Model, z: f64, level: &str) -> Result<()> {
    let f = &m.fit;
    let origin = m.data.start.iter().copied().filter(|s| s.is_finite()).fold(0.0, f64::min);
    let end = m.time.iter().copied().fold(0.0, f64::max);
    let reference = m.design.center();
    let mut profiles: Vec<(String, Vec<At>)> = vec![];
    for (i, q) in p.profiles.iter().enumerate() {
        let point = m.design.point(q)?;
        profiles.push((if q.name.trim().is_empty() { tf!("Perfil {}", i + 1) } else { q.name.trim().to_string() }, point));
    }
    if profiles.is_empty() {
        profiles.push((t!("Referencia").to_string(), reference.clone()));
    }
    if profiles.len() > 20 {
        return Err(StatError::invalid(t!("Se pueden comparar hasta 20 perfiles.")));
    }
    let strata: Vec<usize> = (0..m.strata.len()).filter(|s| f.moments.iter().any(|k| k.stratum == *s)).collect();
    let curve = |point: &[At], s: usize| { let q = m.within(point, s); f.curve(&m.covariance, s, |t| m.row(&q, p.time_function, t)) };
    let mut all = vec![];
    for (name, point) in &profiles {
        for s in &strata {
            let label = if strata.len() > 1 { format!("{name} · {}", m.strata[*s]) } else { name.clone() };
            all.push((label, point, *s, curve(point, *s)));
        }
    }
    // Curves.
    let few = &all[..all.len().min(12)];
    let mut lines = vec![];
    let mut bands = vec![];
    for (label, _, _, c) in few {
        let (x, y) = steps(c, z, origin, end);
        lines.push(LineSeries::new(label, &x, &y[0]).step());
        if few.len() <= 3 {
            let (bx, lo) = corners(&x, &y[1]);
            bands.push(Band::new(&tf!("IC {} · {}", level, label), &bx, &lo, &corners(&x, &y[2]).1));
        }
    }
    out.charts.push(Chart::new("predicted", t!("Supervivencia predicha"), ChartData::Line { series: lines, bands, points: vec![], markers: vec![Marker::y(50.0, "")], x_axis: Default::default() }).labels(&p.time, t!("% sin evento")));

    // Values of the profiles, their risk and their median.
    let (low, high) = (tf!("IC {} inf.", level), tf!("IC {} sup.", level));
    let steady = m.coefficients.iter().all(|c| !c.timed) && f.infinite.iter().all(Option::is_none);
    let mut table = ResultTable::new("profiles", t!("Perfiles"), &[(t!("Perfil"), Nf::Auto), (t!("Valores"), Nf::Auto), (t!("Riesgo relativo"), Nf::Auto), (low.as_str(), Nf::Auto), (high.as_str(), Nf::Auto), (t!("Mediana"), Nf::Auto), (low.as_str(), Nf::Auto), (high.as_str(), Nf::Auto)]);
    for (label, point, s, c) in &all {
        let own = m.within(point, *s);
        let base = m.within(&reference, *s);
        let x: Vec<f64> = m.row(&own, p.time_function, 1.0).iter().zip(m.row(&base, p.time_function, 1.0)).map(|(a, b)| a - b).collect();
        let r = if steady { ratio(dot(&x, &f.beta), quadratic(&m.covariance, &x).max(0.0).sqrt(), z) } else { [f64::NAN; 3] };
        let q = c.quantile(0.5, z);
        table.push(vec![label.as_str().into(), m.design.describe(&own).into(), r[0].into(), r[1].into(), r[2].into(), q[0].into(), q[1].into(), q[2].into()]);
    }
    out.tables.push(table);
    let mut times = p.times.clone();
    if times.iter().any(|t| !t.is_finite()) {
        return Err(StatError::invalid(t!("Los tiempos deben ser números.")));
    }
    if times.is_empty() {
        let mut e: Vec<f64> = f.moments.iter().flat_map(|k| std::iter::repeat_n(k.time, k.deaths.len())).collect();
        e.sort_by(f64::total_cmp);
        times = [0.25, 0.5, 0.75].iter().map(|q| e[((e.len() - 1) as f64 * q) as usize]).collect();
    }
    times.sort_by(f64::total_cmp);
    times.dedup();
    let mut table = ResultTable::new("survival_at", t!("Supervivencia en los tiempos elegidos"), &[(t!("Perfil"), Nf::Auto), (p.time.as_str(), Nf::Auto), (t!("Supervivencia"), Nf::Percent), (low.as_str(), Nf::Percent), (high.as_str(), Nf::Percent)]);
    for (label, _, _, c) in &all {
        for t in &times {
            // Beyond the last time observed the curve says nothing.
            let s = if *t > end { [f64::NAN; 3] } else { c.when(*t).map_or([1.0; 3], |k| c.at(k, z)) };
            table.push(vec![label.as_str().into(), (*t).into(), s[0].into(), s[1].into(), s[2].into()]);
        }
    }
    out.tables.push(table);

    // Baseline of each stratum.
    let mut table = ResultTable::new("baseline", &tf!("Supervivencia basal ({})", m.design.describe(&reference)), &[(t!("Estrato"), Nf::Auto), (p.time.as_str(), Nf::Auto), (t!("Eventos"), Nf::Integer), (t!("Riesgo acumulado"), Nf::Auto), (t!("Supervivencia"), Nf::Percent), (low.as_str(), Nf::Percent), (high.as_str(), Nf::Percent)]).section(Section::Diagnostics);
    let mut series = vec![];
    for s in &strata {
        let c = curve(&reference, *s);
        let name = if strata.len() > 1 { m.strata[*s].clone() } else { t!("Todos").to_string() };
        for (k, moment) in f.moments.iter().filter(|k| k.stratum == *s).enumerate() {
            let v = c.at(k, z);
            table.push(vec![name.as_str().into(), c.time[k].into(), moment.deaths.len().into(), c.hazard[k].into(), v[0].into(), v[1].into(), v[2].into()]);
        }
        let (x, h): (Vec<f64>, Vec<f64>) = ([origin].into_iter().chain(c.time.iter().copied()).collect(), [0.0].into_iter().chain(c.hazard.iter().copied()).collect());
        series.push(LineSeries::new(&name, &x, &h).step());
    }
    if strata.len() == 1 {
        table.columns.remove(0);
        table.rows.iter_mut().for_each(|r| { r.remove(0); });
    }
    out.tables.push(table);
    series.truncate(12);
    out.charts.push(Chart::new("baseline_hazard", t!("Riesgo basal acumulado"), ChartData::Line { series, bands: vec![], points: vec![], markers: vec![], x_axis: Default::default() }).labels(&p.time, t!("Riesgo acumulado")).section(Section::Diagnostics));
    Ok(())
}

/// Martingale and deviance residuals, and what each row changes.
fn residuals(out: &mut AnalysisResult, table: &Table, p: &CoxParams, m: &Model) {
    let f = &m.fit;
    let n = m.rows.len();
    let labels: Vec<String> = (0..n).map(|i| if some(&p.id).is_some() { format!("{} {}", p.id.as_deref().unwrap_or_default(), m.subjects[m.subject[i]]) } else { tf!("fila {}", m.subjects[i]) }).collect();
    let (lp, deviance) = (m.predictor(), m.deviance());
    // Events and censored rows apart.
    let split = |x: &[f64], y: &[f64]| -> Vec<PointSet> {
        [(true, t!("Evento")), (false, t!("Censura"))]
            .into_iter()
            .filter_map(|(e, name)| {
                let k: Vec<usize> = (0..n).filter(|i| m.event[*i] == e && x[*i].is_finite()).collect();
                (!k.is_empty()).then(|| PointSet::new(name, &k.iter().map(|i| x[*i]).collect::<Vec<_>>(), &k.iter().map(|i| y[*i]).collect::<Vec<_>>()).labelled(k.iter().map(|i| labels[*i].clone()).collect()))
            })
            .collect()
    };
    for (i, c) in m.design.covariates.iter().enumerate().take(p.covariates.len()) {
        let Kind::Numeric { values, .. } = &c.kind else { continue };
        if i < 4 {
            let lines = if n >= 10 { vec![smooth(values, &m.martingale)] } else { vec![] };
            out.charts.push(Chart::new(&format!("martingale_{i}"), tf!("Residuos de martingala frente a {}", c.name), scatter(split(values, &m.martingale), lines, vec![], vec![Marker::y(0.0, "")])).labels(&c.name, t!("Residuo de martingala")).section(Section::Diagnostics));
        }
    }
    out.charts.push(Chart::new("deviance", t!("Residuos de desviación"), scatter(split(&lp, &deviance), vec![], vec![], vec![Marker::y(0.0, "")])).labels(t!("Predictor lineal"), t!("Residuo de desviación")).section(Section::Diagnostics));
    let ld = m.influence();
    let at: Vec<f64> = m.rows.iter().map(|r| table.row_number(*r) as f64).collect();
    out.charts.push(Chart::new("influence", t!("Influencia de cada fila"), scatter(split(&at, &ld), vec![], vec![], vec![])).labels(t!("Fila"), t!("Desplazamiento de la verosimilitud")).section(Section::Diagnostics));
    // Changes of the coefficients in standard errors, subject by subject.
    let mut whole = vec![vec![0.0; f.beta.len()]; m.subjects.len()];
    for (s, i) in m.score.iter().zip(&m.subject) {
        whole[*i].iter_mut().zip(s).for_each(|(a, b)| *a += b);
    }
    let se = f.errors();
    let finite: Vec<usize> = (0..f.beta.len()).filter(|j| f.infinite[*j].is_none()).collect();
    let mut changed: Vec<(usize, f64, usize, f64)> = whole
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            let b = super::cox::times(&f.covariance, s);
            let j = finite.iter().copied().max_by(|a, c| (b[*a] / se[*a]).abs().total_cmp(&(b[*c] / se[*c]).abs()))?;
            Some((i, quadratic(&f.covariance, s), j, b[j] / se[j]))
        })
        .collect();
    changed.sort_by(|a, b| b.1.total_cmp(&a.1));
    let who = some(&p.id).map_or(t!("Fila"), String::as_str);
    let mut top = ResultTable::new("influential", t!("Observaciones más influyentes"), &[(who, Nf::Auto), (p.time.as_str(), Nf::Auto), (t!("Evento"), Nf::Auto), (t!("Residuo de desviación"), Nf::Auto), (t!("Desplazamiento de la verosimilitud"), Nf::Auto), (t!("Coeficiente que más cambia"), Nf::Auto), (t!("Cambio aproximado al quitarla (errores típicos)"), Nf::Auto)]).section(Section::Diagnostics);
    for (i, d, j, b) in changed.iter().take(10) {
        // The last row of a subject says how it ended.
        let last = (0..n).filter(|r| m.subject[*r] == *i).max_by(|a, b| m.time[*a].total_cmp(&m.time[*b])).unwrap_or(0);
        top.push(vec![m.subjects[*i].as_str().into(), m.time[last].into(), m.event[last].into(), deviance[last].into(), (*d).into(), m.coefficients[*j].name.as_str().into(), (-b).into()]);
    }
    out.tables.push(top);
    let strongest = changed.iter().max_by(|a, b| a.3.abs().total_cmp(&b.3.abs()));
    if let Some((i, _, j, b)) = strongest {
        let bad = b.abs() > 0.5;
        let mut c = check("influence", t!("Observaciones influyentes"), if bad { Status::Warn } else { Status::Ok }, if bad {
            tf!("Sin «{}» ({}), el coeficiente de {} cambiaría unos {} errores típicos. Comprueba sus datos antes de sacar conclusiones.", m.subjects[*i], who.to_lowercase(), m.coefficients[*j].name, num(b.abs(), 2))
        } else {
            t!("Ninguna observación cambia un coeficiente más de medio error típico.").to_string()
        });
        c.statistic = Some(b.abs());
        out.assumptions.push(c);
    }
    let far = deviance.iter().filter(|d| d.abs() > 3.0).count();
    if far > 0 {
        out.assumptions.push(check("outliers", t!("Residuos de desviación"), Status::Warn, tf!("Filas con un residuo mayor que 3 en valor absoluto: {}. Su evento llegó mucho antes o mucho después de lo previsto.", far)));
    }
}

/// Hazard ratios of the effects that change with time.
fn changing(out: &mut AnalysisResult, p: &CoxParams, m: &Model, z: f64, level: &str) {
    let f = &m.fit;
    let mut e: Vec<f64> = f.moments.iter().map(|k| k.time).collect();
    e.sort_by(f64::total_cmp);
    e.dedup();
    let marks: Vec<f64> = { let mut q: Vec<f64> = [0.1, 0.25, 0.5, 0.75, 0.9].iter().map(|q| e[((e.len() - 1) as f64 * q) as usize]).collect(); q.dedup(); q };
    let (low, high) = (tf!("IC {} inf.", level), tf!("IC {} sup.", level));
    let mut table = ResultTable::new("changing", t!("Razón de riesgos a lo largo del tiempo"), &[(t!("Término"), Nf::Auto), (p.time.as_str(), Nf::Auto), (t!("Razón de riesgos"), Nf::Auto), (low.as_str(), Nf::Auto), (high.as_str(), Nf::Auto)]);
    for (j, c) in m.coefficients.iter().enumerate().filter(|(j, c)| c.timed && f.infinite[*j].is_none()) {
        let Some(i) = m.coefficients.iter().position(|b| !b.timed && b.column == c.column).filter(|i| f.infinite[*i].is_none()) else { continue };
        let at = |t: f64| {
            let g = p.time_function.of(t);
            let v = m.covariance[i][i] + 2.0 * g * m.covariance[i][j] + g * g * m.covariance[j][j];
            ratio(f.beta[i] + g * f.beta[j], v.max(0.0).sqrt(), z)
        };
        let name = &m.coefficients[i].name;
        for t in &marks {
            let r = at(*t);
            table.push(vec![name.as_str().into(), (*t).into(), r[0].into(), r[1].into(), r[2].into()]);
        }
        let r: Vec<[f64; 3]> = e.iter().map(|t| at(*t)).collect();
        let part = |k: usize| r.iter().map(|r| r[k]).collect::<Vec<_>>();
        out.charts.push(Chart::new(&format!("changing_{j}"), tf!("Razón de riesgos de {} a lo largo del tiempo", name), ChartData::Line { series: vec![LineSeries::new(t!("Razón de riesgos"), &e, &part(0))], bands: vec![Band::new(&tf!("IC {}", level), &e, &part(1), &part(2))], points: vec![], markers: vec![Marker::y(1.0, "")], x_axis: Default::default() }).labels(&p.time, t!("Razón de riesgos")));
    }
    out.tables.push(table);
}
