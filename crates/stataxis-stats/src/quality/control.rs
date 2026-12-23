//! Control charts for variables, attributes, small shifts and several
//! variables at once, with the Western Electric and Nelson rules.

use super::{c4, range_constants, spread_of, subgroups, unknown, within, Subgroup, Within};
use crate::descriptive::mean;
use crate::dist::f_quantile;
use crate::fit::Distribution;
use crate::linalg::inverse_spd;
use crate::normality::recommended;
use faer::Mat;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::format::{num, p_value, pct, trimmed};
use stataxis_core::{t, tf, AnalysisResult, AssumptionCheck, Cell, Chart, ChartData, LineSeries, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, StatError, Status, Table};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    XbarR,
    XbarS,
    /// Datos individuales y recorrido móvil.
    IMr,
    /// Proporción de unidades defectuosas.
    P,
    /// Número de unidades defectuosas.
    Np,
    /// Número de defectos.
    C,
    /// Defectos por unidad.
    U,
    Ewma,
    Cusum,
    /// T² de Hotelling, para varias variables a la vez.
    T2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Rules {
    /// Solo los puntos fuera de los límites.
    Limits,
    #[default]
    WesternElectric,
    Nelson,
}

fn default_size() -> usize {
    5
}
fn default_width() -> f64 {
    3.0
}
fn default_lambda() -> f64 {
    0.2
}
fn default_k() -> f64 {
    0.5
}
fn default_h() -> f64 {
    5.0
}
fn default_alpha() -> f64 {
    0.0027
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ControlParams {
    #[serde(default)]
    pub chart: Kind,
    /// Medidas. Con varias columnas, cada fila es un subgrupo; en T² son las variables.
    #[serde(default)]
    pub columns: Vec<String>,
    /// Columna con las unidades defectuosas o los defectos de cada muestra (p, np, c y u).
    #[serde(default)]
    pub counts: Option<String>,
    /// Columna que identifica el subgrupo.
    #[serde(default)]
    pub subgroup: Option<String>,
    /// Medidas consecutivas de cada subgrupo cuando no hay columna que lo identifique.
    #[serde(default = "default_size")]
    pub size: usize,
    /// Columna con el número de unidades inspeccionadas (p, np y u).
    #[serde(default)]
    pub inspected: Option<String>,
    /// Unidades inspeccionadas cuando son siempre las mismas.
    #[serde(default)]
    pub inspected_size: Option<f64>,
    #[serde(default)]
    pub rules: Rules,
    /// Anchura de los límites en desviaciones típicas.
    #[serde(default = "default_width")]
    pub width: f64,
    /// Media conocida; vacío para estimarla.
    #[serde(default)]
    pub center: Option<f64>,
    /// Desviación típica conocida; vacío para estimarla.
    #[serde(default)]
    pub sigma: Option<f64>,
    /// Peso de la última medida en EWMA.
    #[serde(default = "default_lambda")]
    pub lambda: f64,
    /// Holgura de CUSUM, en desviaciones típicas.
    #[serde(default = "default_k")]
    pub slack: f64,
    /// Límite de decisión de CUSUM, en desviaciones típicas.
    #[serde(default = "default_h")]
    pub decision: f64,
    /// Riesgo de falsa alarma de T².
    #[serde(default = "default_alpha")]
    pub alpha: f64,
}

/// A statistic with its centre line and limits at every point.
struct Track {
    id: &'static str,
    title: String,
    y_label: String,
    values: Vec<f64>,
    center: Vec<f64>,
    low: Vec<f64>,
    high: Vec<f64>,
    /// Standard deviation of each point, for the rules of zones.
    sd: Vec<f64>,
    /// Statistics that depend on the previous points only admit the first rule.
    zones: bool,
}

/// Points that break each rule: name and positions.
type Signals = Vec<(String, Vec<usize>)>;

/// `width` moves the first rule; the zones are always of one deviation.
pub fn broken_rules(z: &[f64], rules: Rules, width: f64) -> Signals {
    let n = z.len();
    // Last point of every run of `len` where at least `need` fulfil the condition on one side.
    let runs = |len: usize, need: usize, limit: f64| -> Vec<usize> {
        (len.max(1) - 1..n)
            .filter(|i| {
                let w = &z[i + 1 - len..=*i];
                [1.0, -1.0].iter().any(|s| s * z[*i] > limit && w.iter().filter(|v| *s * **v > limit).count() >= need)
            })
            .collect()
    };
    let mut out: Signals = vec![(tf!("Un punto a más de {} σ del centro", num(width, if width.fract() == 0.0 { 0 } else { 2 })), (0..n).filter(|i| z[*i].abs() > width).collect())];
    let trend = |len: usize| -> Vec<usize> { (len - 1..n).filter(|i| { let w = &z[i + 1 - len..=*i]; w.windows(2).all(|p| p[1] > p[0]) || w.windows(2).all(|p| p[1] < p[0]) }).collect() };
    match rules {
        Rules::Limits => {}
        Rules::WesternElectric => {
            out.push((t!("Dos de tres puntos seguidos a más de 2 σ, en el mismo lado").into(), runs(3, 2, 2.0)));
            out.push((t!("Cuatro de cinco puntos seguidos a más de 1 σ, en el mismo lado").into(), runs(5, 4, 1.0)));
            out.push((t!("Ocho puntos seguidos en el mismo lado del centro").into(), runs(8, 8, 0.0)));
        }
        Rules::Nelson => {
            out.push((t!("Nueve puntos seguidos en el mismo lado del centro").into(), runs(9, 9, 0.0)));
            out.push((t!("Seis puntos seguidos subiendo o bajando").into(), trend(6)));
            out.push((t!("Catorce puntos seguidos alternando arriba y abajo").into(), (13..n).filter(|i| { let w = &z[i - 13..=*i]; w.windows(3).all(|p| (p[1] - p[0]) * (p[2] - p[1]) < 0.0) }).collect()));
            out.push((t!("Dos de tres puntos seguidos a más de 2 σ, en el mismo lado").into(), runs(3, 2, 2.0)));
            out.push((t!("Cuatro de cinco puntos seguidos a más de 1 σ, en el mismo lado").into(), runs(5, 4, 1.0)));
            out.push((t!("Quince puntos seguidos a menos de 1 σ del centro").into(), (14..n).filter(|i| z[i - 14..=*i].iter().all(|v| v.abs() < 1.0)).collect()));
            out.push((t!("Ocho puntos seguidos a más de 1 σ del centro, a ambos lados").into(), (7..n).filter(|i| { let w = &z[i - 7..=*i]; w.iter().all(|v| v.abs() > 1.0) && w.iter().any(|v| *v > 0.0) && w.iter().any(|v| *v < 0.0) }).collect()));
        }
    }
    out
}

fn draw(out: &mut AnalysisResult, t: &Track, labels: &[String], bad: &[usize], x_label: &str) {
    let x: Vec<f64> = (1..=t.values.len()).map(|i| i as f64).collect();
    let line = |name: &str, y: &[f64]| {
        let constant = y.iter().all(|v| (v - y[0]).abs() < 1e-12 * v.abs().max(1.0));
        let l = LineSeries::new(name, &x, y).dashed();
        // Limits that change are flat along each subgroup.
        if constant || t.id == "ewma" { l } else { l.step() }
    };
    let mut lines = vec![LineSeries::new(&t.y_label, &x, &t.values)];
    if t.id != "cusum" && t.id != "cusum_low" {
        lines.push(line(t!("Centro"), &t.center));
    }
    lines.extend([&t.high, &t.low].into_iter().filter(|v| v.iter().all(|v| v.is_finite())).map(|v| line(t!("Límites"), v)));
    let set = |name: &str, out: bool| {
        let k: Vec<usize> = (0..x.len()).filter(|i| bad.contains(i) == out && t.values[*i].is_finite()).collect();
        PointSet::new(name, &k.iter().map(|i| x[*i]).collect::<Vec<_>>(), &k.iter().map(|i| t.values[*i]).collect::<Vec<_>>()).labelled(k.iter().map(|i| labels[*i].clone()).collect())
    };
    let points = vec![set(t!("Dentro"), false), set(t!("Con señal"), true)];
    out.charts.push(Chart::new(t.id, t.title.clone(), ChartData::Scatter { points, lines, bands: vec![], markers: vec![], vectors: vec![] }).labels(x_label, &t.y_label));
}

struct Study {
    tracks: Vec<Track>,
    labels: Vec<String>,
    /// Estimates shown as metrics.
    metrics: Vec<Metric>,
    x_label: String,
}

fn sizes(table: &Table, p: &ControlParams, rows: &[usize]) -> Result<Vec<f64>> {
    let v = match (p.inspected.as_ref().filter(|c| !c.is_empty()), p.inspected_size) {
        (Some(c), _) => {
            let v = table.numeric(c)?;
            rows.iter().map(|i| v[*i]).collect::<Vec<_>>()
        }
        (None, Some(n)) => vec![n; rows.len()],
        _ => return Err(unknown(t!("Unidades inspeccionadas"))),
    };
    if v.iter().any(|n| !(n.is_finite() && *n > 0.0)) {
        return Err(StatError::invalid(t!("Las unidades inspeccionadas deben ser positivas en todas las filas.")));
    }
    Ok(v)
}

fn attributes(table: &Table, p: &ControlParams) -> Result<Study> {
    let column = p.counts.as_ref().filter(|c| !c.is_empty()).ok_or_else(|| unknown(t!("Recuentos")))?;
    let v = table.numeric(column)?;
    let rows: Vec<usize> = (0..v.len()).filter(|i| v[*i].is_finite()).collect();
    let x: Vec<f64> = rows.iter().map(|i| v[*i]).collect();
    if x.len() < 2 {
        return Err(StatError::insufficient(column, 2, x.len()));
    }
    if x.iter().any(|x| *x < 0.0 || x.fract() != 0.0) {
        return Err(StatError::invalid(t!("Los recuentos deben ser enteros desde 0.")));
    }
    let n = if p.chart == Kind::C { vec![1.0; x.len()] } else { sizes(table, p, &rows)? };
    let binomial = matches!(p.chart, Kind::P | Kind::Np);
    if binomial && x.iter().zip(&n).any(|(x, n)| x > n) {
        return Err(StatError::invalid(t!("Hay más unidades defectuosas que inspeccionadas.")));
    }
    let rate = p.center.map_or_else(|| x.iter().sum::<f64>() / n.iter().sum::<f64>(), |c| if p.chart == Kind::Np { c / n[0] } else { c });
    if !(rate > 0.0) || binomial && rate >= 1.0 {
        return Err(StatError::invalid(t!("Con ese centro no hay variación: todos los recuentos son cero o todas las unidades son defectuosas.")));
    }
    let variance = if binomial { rate * (1.0 - rate) } else { rate };
    let whole = matches!(p.chart, Kind::Np | Kind::C);
    let mut t = Track { id: "attribute", title: String::new(), y_label: String::new(), values: vec![], center: vec![], low: vec![], high: vec![], sd: vec![], zones: true };
    for (x, n) in x.iter().zip(&n) {
        let k = if whole { *n } else { 1.0 };
        let sd = k * (variance / n).sqrt();
        t.values.push(x / n * k);
        t.center.push(rate * k);
        t.sd.push(sd);
        t.low.push((rate * k - p.width * sd).max(0.0));
        t.high.push(if binomial { (rate * k + p.width * sd).min(k) } else { rate * k + p.width * sd });
    }
    (t.title, t.y_label) = match p.chart {
        Kind::P => (tf!("Carta p · {}", column), t!("Proporción defectuosa").into()),
        Kind::Np => (tf!("Carta np · {}", column), t!("Unidades defectuosas").into()),
        Kind::C => (tf!("Carta c · {}", column), t!("Defectos").into()),
        _ => (tf!("Carta u · {}", column), t!("Defectos por unidad").into()),
    };
    let label = if binomial { t!("Proporción media") } else { t!("Media de defectos") };
    Ok(Study { metrics: vec![Metric::new("center", label, rate)], labels: rows.iter().map(|r| table.row_number(*r).to_string()).collect(), tracks: vec![t], x_label: t!("Muestra").into() })
}

/// Known or estimated centre and deviation.
fn estimates(p: &ControlParams, groups: &[Subgroup], method: Within) -> Result<(f64, f64)> {
    if p.sigma.is_some_and(|s| !(s > 0.0)) {
        return Err(StatError::invalid(t!("La desviación típica conocida debe ser positiva.")));
    }
    let all: Vec<f64> = groups.iter().flat_map(|g| g.values.iter().copied()).collect();
    let sigma = p.sigma.map_or_else(|| within(groups, method).map(|s| s.0), Ok)?;
    Ok((p.center.unwrap_or_else(|| mean(&all)), sigma))
}

fn variables(table: &Table, p: &ControlParams) -> Result<Study> {
    let single = p.chart == Kind::IMr;
    if single && p.columns.len() != 1 {
        return Err(StatError::invalid(t!("La carta de datos individuales usa una sola columna.")));
    }
    let groups = if single { subgroups(table, &p.columns, None, 1)? } else { subgroups(table, &p.columns, p.subgroup.as_ref(), p.size)? };
    if groups.len() < 2 {
        return Err(StatError::insufficient(t!("la carta de control"), 2, groups.len()));
    }
    let name = p.columns.join(", ");
    let n: Vec<f64> = groups.iter().map(|g| g.values.len() as f64).collect();
    let means: Vec<f64> = groups.iter().map(|g| mean(&g.values)).collect();
    let paired = matches!(p.chart, Kind::XbarR | Kind::XbarS);
    if paired && n.iter().any(|n| *n < 2.0) {
        return Err(StatError::invalid(t!("Todos los subgrupos necesitan al menos dos medidas; para datos individuales usa la carta I-MR.")));
    }
    let individual = n.iter().all(|n| *n == 1.0);
    let method = match p.chart {
        Kind::XbarR => Within::Range,
        Kind::XbarS => Within::Std,
        _ if individual => Within::MovingRange,
        _ => Within::Pooled,
    };
    let (mu, sigma) = estimates(p, &groups, method)?;
    let sd: Vec<f64> = n.iter().map(|n| sigma / n.sqrt()).collect();
    let m = groups.len();
    let mut metrics = vec![Metric::new("center", t!("Media del proceso"), mu).format(Nf::Fine), Metric::new("sigma", t!("Desviación típica del proceso"), sigma)];
    let mut tracks = vec![];
    match p.chart {
        Kind::Ewma => {
            if !(p.lambda > 0.0 && p.lambda <= 1.0) {
                return Err(StatError::invalid(t!("El peso λ debe estar entre 0 y 1.")));
            }
            let (mut z, mut v) = (mu, 0.0);
            let mut t = Track { id: "ewma", title: tf!("Carta EWMA · {}", name), y_label: t!("Media ponderada").into(), values: vec![], center: vec![mu; m], low: vec![], high: vec![], sd: vec![], zones: false };
            for i in 0..m {
                z = p.lambda * means[i] + (1.0 - p.lambda) * z;
                v = p.lambda.powi(2) * sd[i].powi(2) + (1.0 - p.lambda).powi(2) * v;
                t.values.push(z);
                t.sd.push(v.sqrt());
                t.low.push(mu - p.width * v.sqrt());
                t.high.push(mu + p.width * v.sqrt());
            }
            tracks.push(t);
        }
        Kind::Cusum => {
            if !(p.slack >= 0.0 && p.decision > 0.0) {
                return Err(StatError::invalid(t!("La holgura no puede ser negativa y el límite de decisión debe ser positivo.")));
            }
            let (mut up, mut down) = (0.0f64, 0.0f64);
            let (mut a, mut b) = (vec![], vec![]);
            for i in 0..m {
                let z = (means[i] - mu) / sd[i];
                up = (up + z - p.slack).max(0.0);
                down = (down - z - p.slack).max(0.0);
                a.push(up);
                b.push(-down);
            }
            let side = |id, title: String, label: &str, values: Vec<f64>, sign: f64| Track { id, title, y_label: label.into(), values, center: vec![0.0; m], low: vec![if sign < 0.0 { -p.decision } else { f64::NAN }; m], high: vec![if sign > 0.0 { p.decision } else { f64::NAN }; m], sd: vec![p.decision / p.width; m], zones: false };
            tracks.push(side("cusum", tf!("CUSUM hacia arriba · {}", name), t!("Suma acumulada (σ)"), a, 1.0));
            tracks.push(side("cusum_low", tf!("CUSUM hacia abajo · {}", name), t!("Suma acumulada (σ)"), b, -1.0));
        }
        _ => {
            tracks.push(Track { id: "location", title: if single { tf!("Carta de individuos · {}", name) } else { tf!("Carta de medias · {}", name) }, y_label: if single { name.clone() } else { t!("Media").into() }, center: vec![mu; m], low: sd.iter().map(|s| mu - p.width * s).collect(), high: sd.iter().map(|s| mu + p.width * s).collect(), sd: sd.clone(), values: means.clone(), zones: true });
            let mut known: std::collections::BTreeMap<usize, (f64, f64)> = std::collections::BTreeMap::new();
            let mut constants = |n: usize, range: bool| *known.entry(n).or_insert_with(|| if range { range_constants(n) } else { let c = c4(n as f64); (c, (1.0 - c * c).sqrt()) });
            let (id, title, label, values, shape): (_, _, _, Vec<f64>, Vec<(f64, f64)>) = if single {
                let v: Vec<f64> = std::iter::once(f64::NAN).chain(means.windows(2).map(|w| (w[1] - w[0]).abs())).collect();
                ("moving_range", tf!("Carta de recorridos móviles · {}", name), t!("Recorrido móvil"), v, vec![constants(2, true); m])
            } else if p.chart == Kind::XbarR {
                ("range", tf!("Carta de recorridos · {}", name), t!("Recorrido"), groups.iter().map(|g| spread_of(&g.values)).collect(), n.iter().map(|n| constants(*n as usize, true)).collect())
            } else {
                ("std", tf!("Carta de desviaciones típicas · {}", name), t!("Desviación típica"), groups.iter().map(|g| crate::descriptive::std_dev(&g.values)).collect(), n.iter().map(|n| constants(*n as usize, false)).collect())
            };
            tracks.push(Track { id, title, y_label: label.into(), values, center: shape.iter().map(|c| c.0 * sigma).collect(), low: shape.iter().map(|c| (c.0 - p.width * c.1).max(0.0) * sigma).collect(), high: shape.iter().map(|c| (c.0 + p.width * c.1) * sigma).collect(), sd: shape.iter().map(|c| c.1 * sigma).collect(), zones: false });
            metrics.push(Metric::new("center_spread", label, tracks[1].center[0]));
        }
    }
    let x_label = if p.columns.len() > 1 || individual { t!("Fila").to_string() } else { p.subgroup.clone().filter(|g| !g.is_empty()).unwrap_or_else(|| t!("Subgrupo").into()) };
    Ok(Study { tracks, labels: groups.into_iter().map(|g| g.label).collect(), metrics, x_label })
}

/// Hotelling's T² of rows or of subgroups, with what each variable adds.
fn hotelling(table: &Table, p: &ControlParams, out: &mut AnalysisResult) -> Result<Study> {
    let k = p.columns.len();
    if !(2..=20).contains(&k) {
        return Err(StatError::invalid(t!("La carta T² necesita entre 2 y 20 variables.")));
    }
    if !(p.alpha > 0.0 && p.alpha < 0.5) {
        return Err(StatError::invalid(t!("El nivel de significación debe estar entre 0 y 0,5.")));
    }
    let cols = p.columns.iter().map(|c| table.numeric(c)).collect::<Result<Vec<_>>>()?;
    let rows: Vec<usize> = (0..table.n_rows()).filter(|i| cols.iter().all(|c| c[*i].is_finite())).collect();
    // Rows of each subgroup, in order of appearance.
    let mut groups: Vec<(String, Vec<usize>)> = vec![];
    if let Some(g) = p.subgroup.as_ref().filter(|g| !g.is_empty()) {
        let f = table.factor(g)?;
        for i in &rows {
            let Some(c) = f.codes[*i] else { continue };
            match groups.iter_mut().find(|x| x.0 == f.levels[c]) {
                Some(x) => x.1.push(*i),
                None => groups.push((f.levels[c].clone(), vec![*i])),
            }
        }
    } else {
        let size = p.size.max(1);
        groups = rows.chunks(size).enumerate().map(|(j, c)| (if size == 1 { table.row_number(c[0]).to_string() } else { (j + 1).to_string() }, c.to_vec())).collect();
        if size > 1 && groups.last().is_some_and(|g| g.1.len() < size) {
            groups.pop();
        }
    }
    let m = groups.len();
    let n = groups.first().map_or(0, |g| g.1.len());
    if groups.iter().any(|g| g.1.len() != n) {
        return Err(StatError::invalid(t!("La carta T² necesita subgrupos del mismo tamaño.")));
    }
    let (fm, fn_, fk) = (m as f64, n as f64, k as f64);
    let df2 = if n > 1 { fm * fn_ - fm - fk + 1.0 } else { fm - fk - 1.0 };
    if df2 <= 0.0 {
        return Err(StatError::insufficient(t!("la carta de control"), k + 2, m));
    }
    let averages: Vec<Vec<f64>> = groups.iter().map(|g| cols.iter().map(|c| g.1.iter().map(|i| c[*i]).sum::<f64>() / fn_).collect()).collect();
    let center: Vec<f64> = (0..k).map(|j| averages.iter().map(|a| a[j]).sum::<f64>() / fm).collect();
    let mut s = Mat::<f64>::zeros(k, k);
    for (g, a) in groups.iter().zip(&averages) {
        for i in &g.1 {
            let base = if n > 1 { a } else { &center };
            for x in 0..k {
                for y in 0..k {
                    s[(x, y)] += (cols[x][*i] - base[x]) * (cols[y][*i] - base[y]);
                }
            }
        }
    }
    let df = if n > 1 { fm * (fn_ - 1.0) } else { fm - 1.0 };
    let s = Mat::from_fn(k, k, |i, j| s[(i, j)] / df);
    let statistic = |keep: &[usize]| -> Result<Vec<f64>> {
        let q = keep.len();
        let inv = inverse_spd(Mat::from_fn(q, q, |i, j| s[(keep[i], keep[j])]).as_ref(), t!("la carta T²"))?;
        Ok(averages.iter().map(|a| fn_ * (0..q).map(|x| (0..q).map(|y| (a[keep[x]] - center[keep[x]]) * inv[(x, y)] * (a[keep[y]] - center[keep[y]])).sum::<f64>()).sum::<f64>()).collect())
    };
    let t2 = statistic(&(0..k).collect::<Vec<_>>())?;
    // Limit for the same data that gave the estimates.
    let limit = if n > 1 {
        fk * (fm - 1.0) * (fn_ - 1.0) / df2 * f_quantile(1.0 - p.alpha, fk, df2)
    } else {
        (fm - 1.0).powi(2) / fm * Distribution::Beta { alpha: fk / 2.0, beta: df2 / 2.0, min: 0.0, max: 1.0 }.quantile(1.0 - p.alpha)
    };
    let mut head = vec![(t!("Punto"), Nf::Auto), ("T²", Nf::Auto)];
    head.extend(p.columns.iter().map(|c| (c.as_str(), Nf::Auto)));
    let mut parts = ResultTable::new("contributions", t!("Qué variable causa cada señal (T² que aporta)"), &head);
    let without = (0..k).map(|j| statistic(&(0..k).filter(|x| *x != j).collect::<Vec<_>>())).collect::<Result<Vec<_>>>()?;
    for i in (0..m).filter(|i| t2[*i] > limit) {
        let mut row: Vec<Cell> = vec![groups[i].0.as_str().into(), t2[i].into()];
        row.extend(without.iter().map(|w| Cell::from(t2[i] - w[i])));
        parts.push(row);
    }
    if !parts.rows.is_empty() {
        out.tables.push(parts);
    }
    let mut e = ResultTable::new("estimates", t!("Medias y desviaciones típicas"), &[(t!("Variable"), Nf::Auto), (t!("Media"), Nf::Auto), (t!("Desviación típica"), Nf::Auto)]);
    for j in 0..k {
        e.push(vec![p.columns[j].as_str().into(), center[j].into(), s[(j, j)].sqrt().into()]);
    }
    out.tables.push(e);
    let track = Track { id: "t2", title: tf!("Carta T² · {}", p.columns.join(", ")), y_label: "T²".into(), center: vec![fk; m], low: vec![f64::NAN; m], high: vec![limit; m], sd: vec![limit / p.width; m], values: t2, zones: false };
    Ok(Study { tracks: vec![track], labels: groups.into_iter().map(|g| g.0).collect(), metrics: vec![Metric::new("limit", t!("Límite de T²"), limit), Metric::new("variables", t!("Variables"), k).format(Nf::Integer)], x_label: if n > 1 { t!("Subgrupo").into() } else { t!("Fila").into() } })
}

pub fn control(table: &Table, p: &ControlParams) -> Result<AnalysisResult> {
    if !(p.width > 0.0 && p.width <= 6.0) {
        return Err(StatError::invalid(t!("La anchura de los límites debe estar entre 0 y 6 desviaciones típicas.")));
    }
    let mut out = AnalysisResult::new(Module::Stats, "");
    let s = match p.chart {
        Kind::P | Kind::Np | Kind::C | Kind::U => attributes(table, p)?,
        Kind::T2 => hotelling(table, p, &mut out)?,
        _ => variables(table, p)?,
    };
    out.title = if p.chart == Kind::Cusum { tf!("Carta CUSUM · {}", p.columns.join(", ")) } else { s.tracks[0].title.clone() };
    let m = s.labels.len();
    let mut signals = ResultTable::new("signals", t!("Señales de falta de control"), &[(t!("Carta"), Nf::Auto), (t!("Regla"), Nf::Auto), (t!("Veces"), Nf::Integer), (t!("Puntos"), Nf::Auto)]);
    let mut points = ResultTable::new("points", t!("Puntos de la carta"), &[(t!("Punto"), Nf::Auto), (t!("Carta"), Nf::Auto), (t!("Valor"), Nf::Fine), (t!("Límite inferior"), Nf::Fine), (t!("Centro"), Nf::Fine), (t!("Límite superior"), Nf::Fine), (t!("Señal"), Nf::Auto)]);
    let mut limits = ResultTable::new("limits", t!("Límites de control"), &[(t!("Carta"), Nf::Auto), (t!("Límite inferior"), Nf::Fine), (t!("Centro"), Nf::Fine), (t!("Límite superior"), Nf::Fine)]);
    let mut all_bad: Vec<usize> = vec![];
    let mut spread_bad = false;
    for (k, t) in s.tracks.iter().enumerate() {
        let z: Vec<f64> = if t.zones {
            (0..m).map(|i| (t.values[i] - t.center[i]) / t.sd[i]).collect()
        } else {
            // Past a limit or not, whatever the shape of the statistic.
            (0..m).map(|i| if t.values[i] > t.high[i] { p.width + 1.0 } else if t.values[i] < t.low[i] { -p.width - 1.0 } else { 0.0 }).collect()
        };
        let found = broken_rules(&z, if t.zones { p.rules } else { Rules::Limits }, p.width);
        let mut bad: Vec<usize> = found.iter().flat_map(|r| r.1.clone()).collect();
        bad.sort_unstable();
        bad.dedup();
        for (rule, at) in &found {
            if !at.is_empty() {
                let list: Vec<&str> = at.iter().take(15).map(|i| s.labels[*i].as_str()).collect();
                let rule = if t.zones { rule.clone() } else { t!("Fuera de los límites").to_string() };
                signals.push(vec![t.title.as_str().into(), rule.into(), at.len().into(), format!("{}{}", list.join("; "), if at.len() > 15 { "…" } else { "" }).into()]);
            }
        }
        let flat = |v: &[f64]| if v.iter().all(|x| (x - v[0]).abs() <= 1e-9 * x.abs().max(1e-300)) { Cell::from(v[0]) } else if v[0].is_nan() { Cell::Null } else { t!("variable").into() };
        limits.push(vec![t.title.as_str().into(), flat(&t.low), flat(&t.center), flat(&t.high)]);
        for i in 0..m {
            if t.values[i].is_finite() {
                points.push(vec![s.labels[i].as_str().into(), t.title.as_str().into(), t.values[i].into(), t.low[i].into(), t.center[i].into(), t.high[i].into(), Cell::Bool(bad.contains(&i))]);
            }
        }
        draw(&mut out, t, &s.labels, &bad, &s.x_label);
        spread_bad |= k == 1 && !bad.is_empty() && !matches!(p.chart, Kind::Cusum);
        all_bad.extend(bad);
    }
    all_bad.sort_unstable();
    all_bad.dedup();
    out.metrics = s.metrics;
    out.metrics.push(Metric::new("signals", t!("Puntos con señal"), all_bad.len()).format(Nf::Integer).tone(if all_bad.is_empty() { Status::Ok } else { Status::Violated }));
    out.metrics.push(Metric::new("points", t!("Puntos"), m).format(Nf::Integer));
    let known = p.center.is_some() || p.sigma.is_some();
    out.interpretation.push(if all_bad.is_empty() { t!("El proceso está bajo control estadístico: ningún punto da señal.").to_string() } else { tf!("Puntos con señal: {} de {}. Busca una causa asignable en {}.", all_bad.len(), m, all_bad.iter().take(8).map(|i| s.labels[*i].as_str()).collect::<Vec<_>>().join(", ")) });
    if spread_bad {
        out.interpretation.push(t!("La variabilidad tampoco es estable: resuélvela antes de interpretar la carta de medias, cuyos límites dependen de ella.").into());
    }
    if !all_bad.is_empty() && !known {
        out.interpretation.push(t!("Los límites se han calculado con todos los puntos. Si encuentras la causa de una señal, excluye esas filas con el filtro y repite la carta.").into());
    }
    if !signals.rows.is_empty() {
        out.tables.insert(0, signals);
    }
    out.tables.push(limits);
    out.tables.push(points);
    if m < 20 && !known {
        out.assumptions.push(note("points", t!("Número de puntos"), Status::Warn, tf!("Hay {} puntos; se recomiendan al menos 20 para estimar unos límites fiables.", m)));
    }
    if matches!(p.chart, Kind::IMr | Kind::Ewma | Kind::Cusum | Kind::XbarR | Kind::XbarS) {
        let v: Vec<f64> = match p.chart {
            Kind::IMr => table.numeric_clean(&p.columns[0])?,
            _ => subgroups(table, &p.columns, p.subgroup.as_ref(), p.size)?.iter().map(|g| mean(&g.values)).collect(),
        };
        if let Ok((test, r)) = recommended(&v) {
            let ok = r.p_value >= 0.05;
            let mut c = note("normality", t!("Normalidad"), if ok { Status::Ok } else { Status::Warn }, tf!("{}: {}. {}", test, p_value(r.p_value), if ok { t!("Los puntos son compatibles con una normal.") } else { t!("Los puntos se apartan de la normal: habrá más falsas alarmas de las previstas.") }));
            c.p_value = Some(r.p_value);
            out.assumptions.push(c);
        }
        let mu = mean(&v);
        let r1 = v.windows(2).map(|w| (w[0] - mu) * (w[1] - mu)).sum::<f64>() / v.iter().map(|x| (x - mu).powi(2)).sum::<f64>();
        let bound = 2.0 / (v.len() as f64).sqrt();
        out.assumptions.push(if r1.abs() <= bound { note("independence", t!("Independencia"), Status::Ok, tf!("La autocorrelación entre puntos seguidos es {}, dentro de lo esperable.", num(r1, 2))) } else { note("independence", t!("Independencia"), Status::Warn, tf!("Los puntos seguidos están correlacionados ({}): los límites pueden quedar demasiado estrechos.", num(r1, 2))) });
    }
    if matches!(p.chart, Kind::P | Kind::Np | Kind::C | Kind::U) {
        let t = &s.tracks[0];
        let least = (0..m).map(|i| if p.chart == Kind::P { t.center[i].powi(2) * (1.0 - t.center[i]) / t.sd[i].powi(2) } else if p.chart == Kind::U { t.center[i].powi(2) / t.sd[i].powi(2) } else { t.center[i] }).fold(f64::INFINITY, f64::min);
        out.assumptions.push(if least >= 5.0 { note("expected", t!("Aproximación normal"), Status::Ok, tf!("Se esperan al menos {} casos por muestra: los límites son fiables.", num(least, 1))) } else { note("expected", t!("Aproximación normal"), Status::Warn, tf!("En alguna muestra se esperan solo {} casos: con menos de 5 los límites son aproximados. Agrupa muestras o inspecciona más unidades.", num(least, 1))) });
    }
    out.subtitle = match p.chart {
        Kind::T2 => tf!("Riesgo de falsa alarma {}", pct(p.alpha, 2)),
        Kind::Cusum => tf!("Holgura {} σ, límite {} σ", trimmed(p.slack), trimmed(p.decision)),
        Kind::Ewma => tf!("λ = {}, límites a {} σ", trimmed(p.lambda), trimmed(p.width)),
        _ => tf!("Límites a {} σ", trimmed(p.width)),
    };
    Ok(out)
}

pub(crate) fn note(key: &str, name: &str, status: Status, explanation: String) -> AssumptionCheck {
    AssumptionCheck { key: key.into(), name: name.into(), status, statistic: None, p_value: None, explanation, action: None }
}
