//! Regression of life data: accelerated life models with censoring, the
//! usual transformations of the stress and life at chosen conditions.

use super::aft::{turnbull, Data, Family, Fit, Life};
use super::cox::{dot, quantile};
use super::cox_analysis::forest;
use super::design::{At, Change, Kind, Predictors, Profile, Spec};
use super::{check_confidence, events};
use crate::analysis::{action, check, scatter};
use crate::effects::equation;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::format::{auto, num, p_value, pct, trimmed};
use stataxis_core::{t, tf, AnalysisResult, Band, Cell, Chart, ChartData, LineSeries, Marker, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, RunContext, Section, StatError, Status, Table, Tick};
use stataxis_stats::dist::{chi2_sf, norm_two_sided};
use stataxis_stats::quality::life::{powers, ranks};
use stataxis_stats::quality::survival::Lives;
use std::collections::BTreeMap;

const KIND: &str = "quality.life_regression";

fn default_confidence() -> f64 {
    0.95
}
fn default_percentiles() -> Vec<f64> {
    vec![1.0, 10.0, 50.0, 90.0]
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LifeRegressionParams {
    /// Tiempo hasta el fallo o hasta el final de la observación; con `upper`, el límite inferior de cada intervalo.
    pub time: String,
    /// Límite superior de cada intervalo. Vacío en una fila: seguía en marcha; límite inferior vacío: falló antes del superior; iguales: tiempo exacto.
    #[serde(default)]
    pub upper: Option<String>,
    /// Columna que indica cómo terminó cada unidad; vacía si todas fallaron. No se usa con `upper`.
    #[serde(default)]
    pub status: Option<String>,
    /// Valor de esa columna que significa fallo.
    #[serde(default)]
    pub failed: Option<String>,
    /// Valor de esa columna que significa que la unidad ya había fallado antes del tiempo anotado (censura por la izquierda).
    #[serde(default)]
    pub left: Option<String>,
    pub covariates: Vec<String>,
    /// Covariables numéricas que se tratan como categorías.
    #[serde(default)]
    pub categorical: Vec<String>,
    /// Nivel de referencia de cada covariable categórica; el primero si falta.
    #[serde(default)]
    pub references: BTreeMap<String, String>,
    /// Interacciones, como `temperatura:tension`.
    #[serde(default)]
    pub interactions: Vec<String>,
    /// Transformación de cada covariable numérica: Arrhenius para temperaturas o potencia inversa para tensiones y cargas.
    #[serde(default)]
    pub changes: BTreeMap<String, Change>,
    #[serde(default)]
    pub distribution: Family,
    /// Condiciones en las que se calcula la vida; los factores de aceleración se refieren a la primera.
    #[serde(default)]
    pub profiles: Vec<Profile>,
    /// Porcentajes de unidades falladas cuyo tiempo se calcula (B10 es el 10 %).
    #[serde(default = "default_percentiles")]
    pub percentiles: Vec<f64>,
    /// Tiempos en los que se calcula la fiabilidad.
    #[serde(default)]
    pub times: Vec<f64>,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
}

struct Model {
    design: Predictors,
    /// Column of the design of each coefficient after the constant.
    columns: Vec<usize>,
    center: Vec<f64>,
    dropped: Vec<String>,
    rows: Vec<usize>,
    data: Data,
}

fn some(name: &Option<String>) -> Option<&String> {
    name.as_ref().filter(|n| !n.is_empty())
}

/// What the columns say of each life; `None` when a row does not say it.
fn read(table: &Table, p: &LifeRegressionParams) -> Result<Vec<Option<Life>>> {
    let time = table.numeric(&p.time)?;
    let positive = |v: f64| if v > 0.0 { Ok(v.ln()) } else { Err(StatError::invalid(tf!("Las duraciones deben ser positivas y hay una de {}.", auto(v)))) };
    if let Some(u) = some(&p.upper) {
        let upper = table.numeric(u)?;
        return time
            .iter()
            .zip(upper)
            .map(|(a, b)| {
                Ok(match (a.is_finite(), b.is_finite()) {
                    (false, false) => None,
                    (true, false) => if *a > 0.0 { Some(Life::Right(a.ln())) } else { None },
                    (false, true) => Some(Life::Left(positive(*b)?)),
                    (true, true) if a > b => return Err(StatError::invalid(tf!("Hay un intervalo que termina antes de empezar: de {} a {}.", auto(*a), auto(*b)))),
                    (true, true) if a == b => Some(Life::Exact(positive(*a)?)),
                    (true, true) if *a <= 0.0 => Some(Life::Left(positive(*b)?)),
                    _ => Some(Life::Interval(a.ln(), b.ln())),
                })
            })
            .collect();
    }
    let state = events(table, p.status.as_ref(), p.failed.as_ref())?;
    let left = match (some(&p.status), some(&p.left)) {
        (Some(_), Some(l)) if some(&p.failed) == Some(l) => return Err(StatError::invalid(tf!("«{}» no puede significar a la vez fallo y fallo anterior.", l))),
        (Some(_), Some(_)) => Some(events(table, p.status.as_ref(), p.left.as_ref())?),
        _ => None,
    };
    time.iter()
        .enumerate()
        .map(|(i, t)| {
            let Some(e) = state[i].filter(|_| t.is_finite()) else { return Ok(None) };
            let before = left.as_ref().is_some_and(|l| l[i] == Some(true));
            Ok(match (e, before) {
                (_, true) => Some(Life::Left(positive(*t)?)),
                (true, _) => Some(Life::Exact(positive(*t)?)),
                // Withdrawn at the start: it says nothing.
                (false, _) => if *t > 0.0 { Some(Life::Right(t.ln())) } else { None },
            })
        })
        .collect()
}

fn build(table: &Table, p: &LifeRegressionParams) -> Result<Model> {
    check_confidence(p.confidence)?;
    if p.covariates.is_empty() {
        return Err(StatError::invalid(t!("Elige al menos una covariable. Sin ellas, usa el ajuste de distribuciones de vida.")));
    }
    for (name, role) in [(Some(&p.time), t!("la duración")), (some(&p.upper), t!("el final del intervalo")), (some(&p.status), t!("el estado"))] {
        if let Some(n) = name.filter(|n| p.covariates.contains(n)) {
            return Err(StatError::invalid(tf!("«{}» ya es {}: no puede explicar la duración.", n, role)));
        }
    }
    let lives = read(table, p)?;
    let mut design = Predictors::new(table, &Spec { covariates: &p.covariates, categorical: &p.categorical, references: &p.references, interactions: &p.interactions, changes: &p.changes, absorbed: &[] })?;
    let rows: Vec<usize> = (0..table.n_rows()).filter(|i| lives[*i].is_some() && design.complete(*i)).collect();
    let y: Vec<Life> = rows.iter().filter_map(|i| lives[*i]).collect();
    let failures = y.iter().filter(|l| l.is_failure()).count();
    if failures < 2 {
        return Err(StatError::invalid(tf!("Hay {} fallos en las filas completas: hacen falta al menos 2.", failures)));
    }
    design.keep(&rows)?;
    let center = design.row(&design.center());
    let m = design.matrix();
    let n = rows.len();
    let x = (0..n).flat_map(|i| [1.0].into_iter().chain(m.iter().zip(&center).map(move |(c, a)| c[i] - a))).collect();
    let mut data = Data { y, x, p: m.len() + 1, scale: vec![0; n] };
    let keep = data.independent();
    let dropped = (1..data.p).filter(|j| !keep.contains(j)).map(|j| design.columns[j - 1].name.clone()).collect();
    if keep.len() < 2 {
        return Err(StatError::invalid(t!("Ninguna covariable varía entre las filas completas: no hay nada que estimar.")));
    }
    if keep.len() < data.p {
        data = data.select(&keep);
    }
    if n <= data.p + 1 {
        return Err(StatError::insufficient(t!("el modelo"), data.p + 2, n));
    }
    let columns = keep.into_iter().filter(|j| *j > 0).map(|j| j - 1).collect();
    Ok(Model { design, columns, center, dropped, rows, data })
}

impl Model {
    /// Row of the matrix at a point, with its constant.
    fn row(&self, point: &[At]) -> Vec<f64> {
        let x = self.design.row(point);
        [1.0].into_iter().chain(self.columns.iter().map(|j| x[*j] - self.center[*j])).collect()
    }
    fn name(&self, j: usize) -> &str {
        &self.design.columns[self.columns[j - 1]].name
    }
    fn of_term(&self, k: usize) -> Vec<usize> {
        (1..self.data.p).filter(|j| self.design.columns[self.columns[j - 1]].term == k).collect()
    }
    fn without(&self, family: Family, k: &[usize], ctx: &RunContext) -> Result<f64> {
        let keep: Vec<usize> = (0..self.data.p).filter(|j| !k.contains(j)).collect();
        Ok(self.data.select(&keep).fit(family, ctx)?.log_likelihood)
    }
    /// Standardised residual at a logarithm of time.
    fn residual(&self, f: &Fit, i: usize, y: f64) -> f64 {
        (y - dot(self.data.row(i), &f.beta)) / f.sigma()
    }
    fn residuals(&self, f: &Fit) -> Vec<Life> {
        (0..self.rows.len())
            .map(|i| {
                let r = |y| self.residual(f, i, y);
                match self.data.y[i] {
                    Life::Exact(y) => Life::Exact(r(y)),
                    Life::Right(y) => Life::Right(r(y)),
                    Life::Left(y) => Life::Left(r(y)),
                    Life::Interval(a, b) => Life::Interval(r(a), r(b)),
                }
            })
            .collect()
    }
}

/// Columns that `F9` writes: median life, standardised and Cox-Snell
/// residuals. An interval counts by its middle.
pub fn fitted(table: &Table, p: &LifeRegressionParams, ctx: &RunContext) -> Result<(Vec<usize>, Vec<Vec<f64>>)> {
    let m = build(table, p)?;
    let f = m.data.fit(p.distribution, ctx)?;
    let median = (0..m.rows.len()).map(|i| (dot(m.data.row(i), &f.beta) + f.sigma() * f.family.position(0.5)).exp()).collect();
    let z: Vec<f64> = m.residuals(&f).iter().map(|l| match *l { Life::Exact(z) | Life::Right(z) | Life::Left(z) => z, Life::Interval(a, b) => (a + b) / 2.0 }).collect();
    let snell = z.iter().map(|z| -f.family.log_survival(*z)).collect();
    Ok((m.rows, vec![median, z, snell]))
}

pub fn life_regression(table: &Table, p: &LifeRegressionParams, ctx: &RunContext) -> Result<AnalysisResult> {
    if p.percentiles.iter().any(|q| !(*q > 0.0 && *q < 100.0)) || p.percentiles.len() > 20 {
        return Err(StatError::invalid(t!("Escribe hasta 20 percentiles entre 0 y 100, sin incluirlos.")));
    }
    if p.times.iter().any(|t| !(t.is_finite() && *t >= 0.0)) || p.times.len() > 20 {
        return Err(StatError::invalid(t!("Escribe hasta 20 tiempos desde 0.")));
    }
    let m = build(table, p)?;
    let family = p.distribution;
    let f = m.data.fit(family, ctx)?;
    let z = quantile(p.confidence);
    let level = pct(p.confidence, 0);
    let (low, high) = (tf!("IC {} inf.", level), tf!("IC {} sup.", level));
    let (n, k) = (m.rows.len(), m.data.p);
    let failures = m.data.y.iter().filter(|l| l.is_failure()).count();
    let mut out = AnalysisResult::new(Module::Stats, tf!("Regresión de datos de vida · {}", some(&p.upper).map_or(p.time.clone(), |u| format!("{} – {u}", p.time))));
    out.subtitle = format!("{} · {}", family.label(), (0..m.design.terms.len()).map(|t| m.design.term(t)).collect::<Vec<_>>().join(" + "));

    let null = m.data.select(&[0]).fit(family, ctx)?;
    let lr = (2.0 * (f.log_likelihood - null.log_likelihood)).max(0.0);
    let p_lr = chi2_sf(lr, (k - 1) as f64);
    let endless = f.infinite.iter().any(Option::is_some);
    let shape = |c: f64| f.tau[0] + c * f.error_of(&vec![0.0; k], 1.0);
    let fixed = family == Family::Exponential;
    out.metrics = vec![
        Metric::new("likelihood_ratio", t!("Razón de verosimilitudes (χ²)"), lr),
        Metric::new("p_value", t!("Valor p"), p_lr).format(Nf::PValue).tone(if p_lr < 0.05 { Status::Ok } else { Status::Warn }),
        if family == Family::Weibull { Metric::new("shape", t!("Forma (β)"), (-f.tau[0]).exp()) } else { Metric::new("scale", t!("Escala (σ)"), f.sigma()) },
        Metric::new("aic", "AIC", f.aic()),
        Metric::new("failures", t!("Fallos"), failures).format(Nf::Integer),
        Metric::new("n", t!("Unidades"), n).format(Nf::Integer),
    ];

    // The constant in the scale of the data.
    let back: Vec<f64> = [1.0].into_iter().chain(m.columns.iter().map(|j| -m.center[*j])).collect();
    let mut coefficients = ResultTable::new("coefficients", t!("Coeficientes de ln(t)"), &[(t!("Término"), Nf::Auto), (t!("Coeficiente"), Nf::Auto), (t!("Error est."), Nf::Auto), ("z", Nf::Auto), (t!("Valor p"), Nf::PValue), (low.as_str(), Nf::Auto), (high.as_str(), Nf::Auto)]);
    let mut line = |name: &str, b: f64, se: f64, sign: Option<f64>| {
        coefficients.push(match sign {
            Some(s) => vec![name.into(), if s > 0.0 { "+∞" } else { "−∞" }.into(), Cell::Null, Cell::Null, Cell::Null, Cell::Null, Cell::Null],
            None => vec![name.into(), b.into(), se.into(), (b / se).into(), norm_two_sided(b / se).into(), (b - z * se).into(), (b + z * se).into()],
        });
    };
    let constant = dot(&back, &f.beta);
    line(t!("(Intercepto)"), constant, f.error_of(&back, 0.0), None);
    for j in 1..k {
        line(m.name(j), f.beta[j], f.error(j), f.infinite[j]);
    }
    if !fixed {
        let (e, s) = (f.sigma(), f.error_of(&vec![0.0; k], 1.0));
        coefficients.push(vec![t!("Escala (σ)").into(), e.into(), (e * s).into(), Cell::Null, Cell::Null, shape(-z).exp().into(), shape(z).exp().into()]);
        if family == Family::Weibull {
            coefficients.push(vec![t!("Forma (β = 1/σ)").into(), (1.0 / e).into(), (s / e).into(), Cell::Null, Cell::Null, (-shape(z)).exp().into(), (-shape(-z)).exp().into()]);
        }
    }
    out.tables.push(coefficients);
    if !endless {
        out.equation = equation("ln(t)", [(t!("(Intercepto)"), constant)].into_iter().chain((1..k).map(|j| (m.name(j), f.beta[j]))));
        out.equation.push_str(&if fixed { " + ε".to_string() } else { format!(" + {}·ε", auto(f.sigma())) });
    }

    // How much each unit multiplies the life and, if it makes sense, the hazard.
    let mut head = vec![(t!("Término"), Nf::Auto), (t!("Multiplica la vida por"), Nf::Auto), (low.as_str(), Nf::Auto), (high.as_str(), Nf::Auto)];
    if family.proportional() {
        head.extend([(t!("Razón de riesgos"), Nf::Auto), (low.as_str(), Nf::Auto), (high.as_str(), Nf::Auto)]);
    }
    let mut factors = ResultTable::new("factors", t!("Efecto de una unidad más o de cada categoría"), &head);
    let mut drawn = vec![];
    for j in (1..k).filter(|j| f.infinite[*j].is_none()) {
        let unit: Vec<f64> = (0..k).map(|i| f64::from(u8::from(i == j))).collect();
        let v = f.factor(&unit, z);
        let plain = !matches!(&m.design.columns[m.columns[j - 1]].parts[..], parts if parts.iter().any(|q| matches!(&m.design.covariates[q.0].kind, Kind::Numeric { change, .. } if *change != Change::None)));
        if plain {
            drawn.push((m.name(j).to_string(), v));
        }
        let mut row: Vec<Cell> = vec![m.name(j).into(), v[0].into(), v[1].into(), v[2].into()];
        if family.proportional() {
            let s = f.sigma();
            let e = f.error_of(&unit.iter().map(|u| -u / s).collect::<Vec<_>>(), f.beta[j] / s);
            let b = -f.beta[j] / s;
            row.extend([b.exp().into(), (b - z * e).exp().into(), (b + z * e).exp().into()]);
        }
        factors.push(row);
    }
    if !factors.rows.is_empty() {
        out.tables.push(factors);
    }
    out.interpretation.push(if p_lr < 0.05 { tf!("Con {} fallos en {} unidades, las covariables explican parte de la duración (razón de verosimilitudes, {}).", failures, n, p_value(p_lr)) } else { tf!("Con {} fallos en {} unidades, las covariables no mejoran de forma significativa al modelo sin ellas (razón de verosimilitudes, {}).", failures, n, p_value(p_lr)) });
    physical(&mut out, &m, &f, z, &level);

    if m.design.terms.len() > 1 {
        let mut tests = ResultTable::new("terms", t!("Contraste de cada término (razón de verosimilitudes)"), &[(t!("Término"), Nf::Auto), ("χ²", Nf::Auto), (t!("Grados de libertad"), Nf::Integer), (t!("Valor p"), Nf::PValue)]);
        for t in 0..m.design.terms.len() {
            let own = m.of_term(t);
            if own.is_empty() {
                continue;
            }
            let above: Vec<usize> = (0..m.design.terms.len()).filter(|b| m.design.terms[*b].len() > m.design.terms[t].len() && m.design.terms[t].iter().all(|c| m.design.terms[*b].contains(c))).flat_map(|b| m.of_term(b)).collect();
            let full = if above.is_empty() { f.log_likelihood } else { m.without(family, &above, ctx)? };
            let chi = (2.0 * (full - m.without(family, &above.iter().chain(&own).copied().collect::<Vec<_>>(), ctx)?)).max(0.0);
            tests.push(vec![m.design.term(t).into(), chi.into(), own.len().into(), chi2_sf(chi, own.len() as f64).into()]);
        }
        out.tables.push(tests);
    }

    meaning(&mut out, p, &m, &f, z);
    conditions(&mut out, p, &m, &f, z, &level)?;
    out.charts.extend(forest("factors", t!("Efecto sobre la vida"), t!("Multiplica la vida por"), &tf!("IC {}", level), &drawn));
    distributions(&mut out, &m, &f, ctx)?;
    fit_checks(&mut out, &m, &f, ctx);
    let omitted = table.n_rows() - n;
    if omitted > 0 {
        out.interpretation.push(tf!("Filas sin algún dato que no entran en el modelo: {}.", omitted));
    }
    out.payload = json!({ "iterations": f.iterations, "log_likelihood": f.log_likelihood });
    Ok(out)
}

/// Activation energies and exponents of the inverse power.
fn physical(out: &mut AnalysisResult, m: &Model, f: &Fit, z: f64, level: &str) {
    let (low, high) = (tf!("IC {} inf.", level), tf!("IC {} sup.", level));
    let mut table = ResultTable::new("physical", t!("Parámetros de aceleración"), &[(t!("Covariable"), Nf::Auto), (t!("Parámetro"), Nf::Auto), (t!("Estimación"), Nf::Auto), (low.as_str(), Nf::Auto), (high.as_str(), Nf::Auto)]);
    for j in (1..m.data.p).filter(|j| f.infinite[*j].is_none()) {
        let c = &m.design.columns[m.columns[j - 1]];
        let [(v, None)] = c.parts[..] else { continue };
        let Kind::Numeric { change, .. } = &m.design.covariates[v].kind else { continue };
        let (b, e) = (f.beta[j], f.error(j));
        let name = m.design.covariates[v].name.as_str();
        if change.is_arrhenius() {
            table.push(vec![name.into(), t!("Energía de activación (eV)").into(), b.into(), (b - z * e).into(), (b + z * e).into()]);
            out.interpretation.push(if b > 0.0 { tf!("La energía de activación asociada a {} es {} eV: la vida se acorta al subir la temperatura.", name, num(b, 3)) } else { tf!("La energía de activación asociada a {} sale negativa ({} eV): la vida se alarga al subir la temperatura, lo contrario de lo que supone Arrhenius.", name, num(b, 3)) });
        } else if *change == Change::InversePower {
            table.push(vec![name.into(), t!("Exponente de la potencia inversa (n)").into(), (-b).into(), (-b - z * e).into(), (-b + z * e).into()]);
            out.interpretation.push(tf!("La vida es proporcional a {} elevado a {}: duplicarlo multiplica la vida por {}.", name, num(b, 3), num(2f64.powf(b), 3)));
        }
    }
    if !table.rows.is_empty() {
        out.tables.push(table);
    }
}

/// What each significant coefficient means.
fn meaning(out: &mut AnalysisResult, p: &LifeRegressionParams, m: &Model, f: &Fit, z: f64) {
    let mut said = 0;
    for j in (1..m.data.p).filter(|j| f.infinite[*j].is_none()) {
        let c = &m.design.columns[m.columns[j - 1]];
        if norm_two_sided(f.beta[j] / f.error(j)) >= 1.0 - p.confidence || c.parts.len() > 1 || said >= 6 {
            continue;
        }
        let (v, category) = c.parts[0];
        let unit: Vec<f64> = (0..m.data.p).map(|i| f64::from(u8::from(i == j))).collect();
        let r = f.factor(&unit, z).map(|v| num(v, 3));
        let name = &m.design.covariates[v].name;
        let text = match (&m.design.covariates[v].kind, category) {
            (Kind::Factor { levels, .. }, Some(l)) => tf!("Con {} = {} la vida es {} veces la de {} (IC de {} a {}), a igualdad del resto.", name, levels[l], r[0], levels[0], r[1], r[2]),
            (Kind::Numeric { change: Change::None, .. }, _) => tf!("Cada unidad más de {} multiplica la vida por {} (IC de {} a {}), a igualdad del resto.", name, r[0], r[1], r[2]),
            _ => continue,
        };
        said += 1;
        out.interpretation.push(if m.design.contained(c.term) { format!("{text} {}", t!("Este valor depende de las variables con las que interactúa: corresponde a su valor cero o de referencia.")) } else { text });
    }
}

/// Percentiles, reliability and acceleration factors at the conditions chosen.
fn conditions(out: &mut AnalysisResult, p: &LifeRegressionParams, m: &Model, f: &Fit, z: f64, level: &str) -> Result<()> {
    let (low, high) = (tf!("IC {} inf.", level), tf!("IC {} sup.", level));
    let mut all: Vec<(String, Vec<At>)> = vec![];
    for (i, q) in p.profiles.iter().enumerate() {
        all.push((if q.name.trim().is_empty() { tf!("Condición {}", i + 1) } else { q.name.trim().to_string() }, m.design.point(q)?));
    }
    if all.is_empty() {
        all.push((t!("Referencia").to_string(), m.design.center()));
    }
    if all.len() > 20 {
        return Err(StatError::invalid(t!("Se pueden comparar hasta 20 condiciones.")));
    }
    let x: Vec<Vec<f64>> = all.iter().map(|a| m.row(&a.1)).collect();
    let time = if some(&p.upper).is_some() { t!("Duración") } else { p.time.as_str() };
    let mut percentiles = p.percentiles.clone();
    percentiles.sort_by(f64::total_cmp);
    percentiles.dedup();
    if !percentiles.is_empty() {
        let mut table = ResultTable::new("percentiles", t!("Percentiles de vida"), &[(t!("Condición"), Nf::Auto), (t!("Valores"), Nf::Auto), (t!("% de fallos"), Nf::Auto), (time, Nf::Auto), (low.as_str(), Nf::Auto), (high.as_str(), Nf::Auto)]);
        for ((name, point), x) in all.iter().zip(&x) {
            for q in &percentiles {
                let v = f.percentile(x, q / 100.0, z);
                table.push(vec![name.as_str().into(), m.design.describe(point).into(), (*q).into(), v[0].into(), v[1].into(), v[2].into()]);
            }
        }
        out.tables.push(table);
    }
    let q = f.percentile(&x[0], 0.5, z);
    out.interpretation.push(tf!("En «{}» ({}), la mitad de las unidades ha fallado a {} (IC de {} a {}).", all[0].0, m.design.describe(&all[0].1), auto(q[0]), auto(q[1]), auto(q[2])));
    if !p.times.is_empty() {
        let mut table = ResultTable::new("reliability", t!("Fiabilidad en los tiempos elegidos"), &[(t!("Condición"), Nf::Auto), (time, Nf::Auto), (t!("Fiabilidad"), Nf::Percent), (low.as_str(), Nf::Percent), (high.as_str(), Nf::Percent)]);
        for ((name, _), x) in all.iter().zip(&x) {
            for t in &p.times {
                let v = f.reliability(x, *t, z);
                table.push(vec![name.as_str().into(), (*t).into(), v[0].into(), v[1].into(), v[2].into()]);
            }
        }
        out.tables.push(table);
    }
    if all.len() > 1 {
        let mut table = ResultTable::new("acceleration", &tf!("Factores de aceleración respecto a «{}»", all[0].0), &[(t!("Condición"), Nf::Auto), (t!("Valores"), Nf::Auto), (t!("Factor de aceleración"), Nf::Auto), (low.as_str(), Nf::Auto), (high.as_str(), Nf::Auto)]);
        for ((name, point), v) in all.iter().zip(&x).skip(1) {
            // How many times faster than in the first condition.
            let d: Vec<f64> = x[0].iter().zip(v).map(|(a, b)| a - b).collect();
            let a = f.factor(&d, z);
            table.push(vec![name.as_str().into(), m.design.describe(point).into(), a[0].into(), a[1].into(), a[2].into()]);
            if table.rows.len() <= 3 {
                out.interpretation.push(tf!("En «{}» los fallos llegan {} veces más deprisa que en «{}» (IC de {} a {}).", name, num(a[0], 2), all[0].0, num(a[1], 2), num(a[2], 2)));
            }
        }
        out.tables.push(table);
    }

    // Conditions that nobody has tested.
    let mut outside = vec![];
    for (c, covariate) in m.design.covariates.iter().enumerate() {
        let Kind::Numeric { values, .. } = &covariate.kind else { continue };
        let (a, b) = values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |r, v| (r.0.min(*v), r.1.max(*v)));
        for (name, point) in &all {
            if let At::Number(v) = point[c] {
                if v < a || v > b {
                    outside.push(tf!("{} = {} en «{}» (ensayado de {} a {})", covariate.name, auto(v), name, auto(a), auto(b)));
                }
            }
        }
    }
    if !outside.is_empty() {
        out.assumptions.push(check("extrapolation", t!("Extrapolación"), Status::Warn, tf!("Hay condiciones fuera de lo ensayado: {}. El resultado depende de que la misma relación y el mismo modo de fallo se mantengan ahí.", outside.join("; "))));
    }

    // Reliability of each condition.
    let few = &all[..all.len().min(12)];
    let end = few.iter().zip(&x).map(|(_, x)| f.percentile(x, 0.99, z)[0]).fold(0.0, f64::max);
    let grid: Vec<f64> = (0..=160).map(|i| end * f64::from(i) / 160.0).collect();
    let (mut series, mut bands) = (vec![], vec![]);
    for ((name, _), x) in few.iter().zip(&x) {
        let v: Vec<[f64; 3]> = grid.iter().map(|t| f.reliability(x, *t, z).map(|v| 100.0 * v)).collect();
        let part = |k: usize| v.iter().map(|v| v[k]).collect::<Vec<_>>();
        series.push(LineSeries::new(name, &grid, &part(0)));
        if few.len() <= 3 {
            bands.push(Band::new(&tf!("IC {} · {}", level, name), &grid, &part(1), &part(2)));
        }
    }
    out.charts.push(Chart::new("reliability", t!("Fiabilidad"), ChartData::Line { series, bands, points: vec![], markers: vec![Marker::y(50.0, "")], x_axis: Default::default() }).labels(time, t!("% que sobrevive")));

    // Life against each numeric covariate, at the first condition.
    for (c, covariate) in m.design.covariates.iter().enumerate() {
        let Kind::Numeric { values, change } = &covariate.kind else { continue };
        let At::Number(here) = all[0].1[c] else { continue };
        let (a, b) = values.iter().copied().chain([here]).chain(all.iter().filter_map(|a| if let At::Number(v) = a.1[c] { Some(v) } else { None })).fold((f64::INFINITY, f64::NEG_INFINITY), |r, v| (r.0.min(v), r.1.max(v)));
        let mut from = a - 0.05 * (b - a);
        if *change == Change::InversePower {
            from = from.max(a * 0.8);
        }
        let grid: Vec<f64> = (0..=80).map(|i| from + (b + 0.05 * (b - a) - from) * f64::from(i) / 80.0).collect();
        let lines: Vec<LineSeries> = [10.0, 50.0, 90.0]
            .iter()
            .enumerate()
            .map(|(k, q)| {
                let y: Vec<f64> = grid
                    .iter()
                    .map(|v| {
                        let mut point = all[0].1.clone();
                        point[c] = At::Number(*v);
                        f.percentile(&m.row(&point), q / 100.0, z)[0].log10()
                    })
                    .collect();
                let s = LineSeries::new(&tf!("{} % de fallos", trimmed(*q)), &grid, &y);
                if k == 1 { s } else { s.dashed() }
            })
            .collect();
        let points: Vec<PointSet> = [(true, t!("Fallos")), (false, t!("Censuras"))]
            .into_iter()
            .filter_map(|(failure, name)| {
                let k: Vec<usize> = (0..m.rows.len()).filter(|i| m.data.y[*i].is_failure() == failure).collect();
                // Each unit moves to the other values of the condition drawn.
                let y = |i: usize| {
                    let mut point = all[0].1.clone();
                    point[c] = At::Number(values[i]);
                    let y = match m.data.y[i] { Life::Exact(y) | Life::Right(y) | Life::Left(y) => y, Life::Interval(a, b) => (a + b) / 2.0 };
                    (y + dot(&m.row(&point), &f.beta) - dot(m.data.row(i), &f.beta)) / std::f64::consts::LN_10
                };
                (!k.is_empty()).then(|| PointSet::new(name, &k.iter().map(|i| values[*i]).collect::<Vec<_>>(), &k.iter().map(|i| y(*i)).collect::<Vec<_>>()))
            })
            .collect();
        let reach = lines.iter().flat_map(|l| l.y.iter()).chain(points.iter().flat_map(|q| q.y.iter())).filter(|v| v.is_finite()).fold((f64::INFINITY, f64::NEG_INFINITY), |r, v| (r.0.min(*v), r.1.max(*v)));
        let own = format!("{} = ", covariate.name);
        let description = m.design.describe(&all[0].1);
        let others: Vec<&str> = description.split("; ").filter(|d| !d.starts_with(&own)).collect();
        let title = if others.is_empty() { tf!("Vida según {}", covariate.name) } else { tf!("Vida según {}, ajustada a {}", covariate.name, others.join("; ")) };
        let mut chart = Chart::new(&format!("stress_{c}"), title, scatter(points, lines, vec![], vec![])).labels(&covariate.name, time);
        chart.y_ticks = powers((reach.0 - 0.05, reach.1 + 0.05));
        out.charts.push(chart);
    }
    Ok(())
}

/// The four distributions with the same covariates.
fn distributions(out: &mut AnalysisResult, m: &Model, f: &Fit, ctx: &RunContext) -> Result<()> {
    let mut fits: Vec<(Family, Option<Fit>)> = vec![];
    for g in Family::ALL {
        ctx.check()?;
        fits.push((g, if g == f.family { Some(f.clone()) } else { m.data.fit(g, ctx).ok() }));
    }
    fits.sort_by(|a, b| a.1.as_ref().map_or(f64::INFINITY, Fit::aic).total_cmp(&b.1.as_ref().map_or(f64::INFINITY, Fit::aic)));
    let least = fits[0].1.as_ref().map_or(f64::NAN, Fit::aic);
    let mut table = ResultTable::new("distributions", t!("Comparación de distribuciones"), &[(t!("Distribución"), Nf::Auto), (t!("Log-verosimilitud"), Nf::Auto), (t!("Parámetros"), Nf::Integer), ("AIC", Nf::Auto), ("BIC", Nf::Auto), (t!("Diferencia de AIC"), Nf::Auto)]).section(Section::Validation);
    for (i, (g, fit)) in fits.iter().enumerate() {
        table.push(match fit {
            Some(h) => vec![g.label().into(), h.log_likelihood.into(), h.parameters().into(), h.aic().into(), (h.parameters() * (m.rows.len() as f64).ln() - 2.0 * h.log_likelihood).into(), (h.aic() - least).into()],
            None => vec![g.label().into(), Cell::Null, Cell::Null, Cell::Null, Cell::Null, Cell::Null],
        });
        if *g == f.family {
            table.strong = vec![i];
        }
    }
    out.tables.push(table);
    let (best, gap) = (fits[0].0, f.aic() - least);
    let mut c = check("distribution", t!("Distribución"), if gap > 2.0 { Status::Warn } else { Status::Ok }, if gap > 2.0 { tf!("{} se ajusta mejor que {}: su AIC es {} menor.", best.label(), f.family.label(), num(gap, 1)) } else if best == f.family { tf!("{} tiene el menor AIC de las cuatro distribuciones.", best.label()) } else { tf!("{} tiene el menor AIC, pero la diferencia con {} es pequeña ({}).", best.label(), f.family.label(), num(gap, 1)) });
    if gap > 2.0 {
        c.action = action(&tf!("Usar {}", best.label()), KIND, json!({ "distribution": best.key() }));
    }
    out.assumptions.push(c);
    Ok(())
}

/// Residuals on probability paper, a common scale and too few failures.
fn fit_checks(out: &mut AnalysisResult, m: &Model, f: &Fit, ctx: &RunContext) {
    let r = m.residuals(f);
    let mut points: Vec<(f64, f64)> = if r.iter().all(|l| matches!(l, Life::Exact(_) | Life::Right(_))) {
        let of = |l: &Life| if let Life::Exact(z) | Life::Right(z) = *l { z } else { f64::NAN };
        ranks(&Lives { name: String::new(), time: r.iter().map(of).collect(), failed: r.iter().map(|l| l.is_failure()).collect() })
    } else {
        turnbull(&r, 4_000_000).unwrap_or_default()
    };
    points.retain(|(x, q)| x.is_finite() && *q > 0.0 && *q < 1.0);
    if points.len() >= 2 {
        let (x, y): (Vec<f64>, Vec<f64>) = points.iter().map(|(x, q)| (*x, f.family.position(*q))).unzip();
        let (a, b) = x.iter().chain(&y).fold((f64::INFINITY, f64::NEG_INFINITY), |r, v| (r.0.min(*v), r.1.max(*v)));
        let name = match f.family {
            Family::Lognormal => t!("Normal estándar"),
            Family::Loglogistic => t!("Logística estándar"),
            _ => t!("Valor extremo estándar"),
        };
        let mut c = Chart::new("probability", t!("Papel probabilístico de los residuos"), scatter(vec![PointSet::new(t!("Residuos"), &x, &y)], vec![LineSeries::new(name, &[a, b], &[a, b])], vec![], vec![])).labels(t!("Residuo estandarizado"), t!("% acumulado de fallos")).section(Section::Diagnostics);
        c.y_ticks = [0.1, 1.0, 5.0, 10.0, 25.0, 50.0, 75.0, 90.0, 95.0, 99.0, 99.9].iter().map(|q| Tick { value: f.family.position(q / 100.0), label: trimmed(*q) }).filter(|t| t.value >= a - 0.3 && t.value <= b + 0.3).collect();
        out.charts.push(c);
    }
    // An interval counts by its middle.
    let seen: Vec<(u8, f64, f64)> = r.iter().enumerate().map(|(i, l)| { let (kind, z) = match *l { Life::Exact(z) => (0, z), Life::Interval(a, b) => (0, (a + b) / 2.0), Life::Left(z) => (1, z), Life::Right(z) => (2, z) }; (kind, dot(m.data.row(i), &f.beta), z) }).collect();
    let sets = [(0, t!("Fallos")), (1, t!("Fallo anterior")), (2, t!("Censuras"))].into_iter().filter_map(|(kind, name)| { let k: Vec<&(u8, f64, f64)> = seen.iter().filter(|e| e.0 == kind).collect(); (!k.is_empty()).then(|| PointSet::new(name, &k.iter().map(|e| e.1).collect::<Vec<_>>(), &k.iter().map(|e| e.2).collect::<Vec<_>>())) }).collect();
    out.charts.push(Chart::new("residuals", t!("Residuos estandarizados"), scatter(sets, vec![], vec![], vec![Marker::y(f.family.position(0.5), t!("mediana"))])).labels(t!("Predictor lineal"), t!("Residuo estandarizado")).section(Section::Diagnostics));

    let ratio = m.data.y.iter().filter(|l| l.is_failure()).count() as f64 / (m.data.p - 1) as f64;
    let mut c = check("events_per_variable", t!("Fallos por coeficiente"), if ratio < 5.0 { Status::Violated } else if ratio < 10.0 { Status::Warn } else { Status::Ok }, if ratio < 5.0 { tf!("Solo hay {} fallos por coeficiente: las estimaciones son inestables. Quita covariables o agrupa categorías; lo habitual es pedir 10.", num(ratio, 1)) } else if ratio < 10.0 { tf!("Hay {} fallos por coeficiente; por debajo de 10 los intervalos y los contrastes son menos fiables.", num(ratio, 1)) } else { tf!("Hay {} fallos por coeficiente.", num(ratio, 1)) });
    c.statistic = Some(ratio);
    out.assumptions.push(c);
    let endless: Vec<&str> = (1..m.data.p).filter(|j| f.infinite[*j].is_some()).map(|j| m.name(j)).collect();
    if !endless.is_empty() {
        out.assumptions.push(check("separation", t!("Separación"), Status::Violated, tf!("Los datos no ponen límite a la vida según {}, seguramente porque en alguna categoría no falló ninguna unidad: el coeficiente crece sin límite y no hay intervalo. Agrupa categorías o quita la variable.", endless.join(", "))));
    }
    if !m.dropped.is_empty() {
        out.assumptions.push(check("aliased", t!("Términos sin información propia"), Status::Warn, tf!("Se han quitado porque son una combinación de los demás: {}.", m.dropped.join(", "))));
    }

    // One scale for each combination of the covariates.
    let mut keys: Vec<Vec<u64>> = (0..m.rows.len()).map(|i| m.data.row(i).iter().map(|v| v.to_bits()).collect()).collect();
    let own = keys.clone();
    keys.sort();
    keys.dedup();
    if f.family == Family::Exponential {
        if let Ok(w) = m.data.fit(Family::Weibull, ctx) {
            let chi = (2.0 * (w.log_likelihood - f.log_likelihood)).max(0.0);
            let v = chi2_sf(chi, 1.0);
            let mut c = check("constant_hazard", t!("Tasa de fallos constante"), if v < 0.05 { Status::Violated } else { Status::Ok }, if v < 0.05 { tf!("Una Weibull de forma {} se ajusta mejor ({}): la tasa de fallos no es constante.", num(1.0 / w.sigma(), 2), p_value(v)) } else { tf!("No hay indicios de que la tasa de fallos cambie con el tiempo ({}).", p_value(v)) });
            (c.statistic, c.p_value) = (Some(chi), Some(v));
            if v < 0.05 {
                c.action = action(&tf!("Usar {}", "Weibull"), KIND, json!({ "distribution": "weibull" }));
            }
            out.assumptions.push(c);
        }
    } else if (2..=20).contains(&keys.len()) {
        let cell: Vec<usize> = own.iter().map(|k| keys.partition_point(|q| q < k)).collect();
        // Only where at least three different failures tell the spread; the
        // rest go with the first of them.
        let enough: Vec<usize> = (0..keys.len())
            .filter(|g| {
                let mut y: Vec<f64> = (0..m.rows.len()).filter(|i| cell[*i] == *g && m.data.y[*i].is_failure()).map(|i| match m.data.y[i] { Life::Interval(a, b) => (a + b) / 2.0, Life::Exact(y) | Life::Left(y) | Life::Right(y) => y }).collect();
                y.sort_by(f64::total_cmp);
                y.dedup();
                y.len() >= 3
            })
            .collect();
        let scale = cell.iter().map(|c| enough.iter().position(|e| e == c).unwrap_or(0)).collect();
        if enough.len() > 1 {
            if let Ok(s) = (Data { scale, ..m.data.clone() }).fit(f.family, ctx) {
                let chi = (2.0 * (s.log_likelihood - f.log_likelihood)).max(0.0);
                let v = chi2_sf(chi, (enough.len() - 1) as f64);
                let mut c = check("common_scale", t!("Misma forma en todas las condiciones"), if v < 0.05 { Status::Warn } else { Status::Ok }, if v < 0.05 { tf!("La dispersión de la vida no es la misma en todas las condiciones ({}): puede que cambie el modo de fallo, y extrapolar es arriesgado.", p_value(v)) } else { tf!("No hay indicios de que la dispersión cambie entre condiciones ({}).", p_value(v)) });
                (c.statistic, c.p_value) = (Some(chi), Some(v));
                out.assumptions.push(c);
            }
        }
    }
}
