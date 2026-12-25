//! Life distributions fitted by maximum likelihood with units that did not
//! fail: Weibull with two and three parameters, exponential, log-normal and
//! log-logistic.

use super::control::note;
use super::survival::{kaplan_meier, read, Lives};
use crate::dist::{chi2_sf, norm_cdf, norm_quantile};
use crate::optimize::nelder_mead;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::format::{auto, num, p_value, pct, trimmed};
use stataxis_core::{t, tf, AnalysisResult, Band, Cell, Chart, ChartData, LineSeries, Marker, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, StatError, Status, Table, Tick};
use statrs::function::gamma::ln_gamma;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Model {
    #[default]
    Weibull,
    /// Con un tiempo mínimo antes del cual no hay fallos.
    Weibull3,
    Exponential,
    Lognormal,
    Loglogistic,
}

impl Model {
    const ALL: [Self; 5] = [Self::Weibull, Self::Weibull3, Self::Exponential, Self::Lognormal, Self::Loglogistic];
    pub fn label(self) -> &'static str {
        match self {
            Self::Weibull => t!("Weibull de 2 parámetros"),
            Self::Weibull3 => t!("Weibull de 3 parámetros"),
            Self::Exponential => t!("Exponencial"),
            Self::Lognormal => t!("Lognormal"),
            Self::Loglogistic => t!("Log-logística"),
        }
    }
    fn parameters(self) -> usize {
        match self {
            Self::Exponential => 1,
            Self::Weibull3 => 3,
            _ => 2,
        }
    }
}

fn default_confidence() -> f64 {
    0.95
}
fn default_percentiles() -> Vec<f64> {
    vec![1.0, 5.0, 10.0, 50.0, 90.0]
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LifeParams {
    /// Tiempo, ciclos o distancia hasta el fallo o hasta el final de la observación.
    pub time: String,
    /// Columna que indica si hubo fallo; vacía si todos fallaron.
    #[serde(default)]
    pub status: Option<String>,
    /// Valor de esa columna que indica un fallo; el resto son censuras.
    #[serde(default)]
    pub failed: Option<String>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub distribution: Model,
    /// Porcentajes de unidades falladas cuyo tiempo se calcula (B10 es el 10 %).
    #[serde(default = "default_percentiles")]
    pub percentiles: Vec<f64>,
    /// Tiempos en los que se calcula la fiabilidad.
    #[serde(default)]
    pub times: Vec<f64>,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
}

/// Logarithms of the density and of the survival of the standard variable of
/// `ln(t)`.
pub fn standard(model: Model, z: f64) -> (f64, f64) {
    match model {
        Model::Lognormal => {
            let tail = norm_cdf(-z);
            let s = if z > 30.0 { -0.5 * z * z - (z * (2.0 * std::f64::consts::PI).sqrt()).ln() } else { tail.ln() };
            (-0.5 * z * z - 0.5 * (2.0 * std::f64::consts::PI).ln(), s)
        }
        Model::Loglogistic => {
            // ln(1 + e^z) without overflow.
            let l = if z > 0.0 { z + (-z).exp().ln_1p() } else { z.exp().ln_1p() };
            (z - 2.0 * l, -l)
        }
        _ => (z - z.exp(), -z.exp()),
    }
}

/// Position of a probability of failure in the standard variable.
pub fn position(model: Model, p: f64) -> f64 {
    match model {
        Model::Lognormal => norm_quantile(p),
        Model::Loglogistic => (p / (1.0 - p)).ln(),
        _ => (-(-p).ln_1p()).ln(),
    }
}

/// Location and scale of `ln(t - threshold)`; the scale of a Weibull is the
/// inverse of its shape.
#[derive(Debug, Clone)]
pub struct Fit {
    pub model: Model,
    /// Location, logarithm of the scale and threshold; as many as parameters.
    pub theta: Vec<f64>,
    pub log_likelihood: f64,
    pub covariance: Option<Vec<Vec<f64>>>,
}

fn unpack(model: Model, th: &[f64]) -> (f64, f64, f64) {
    (th[0], if model == Model::Exponential { 1.0 } else { th[1].exp() }, th.get(2).copied().unwrap_or(0.0))
}

fn likelihood(model: Model, l: &Lives, th: &[f64]) -> f64 {
    let (m, s, g) = unpack(model, th);
    let mut sum = 0.0;
    for (t, failed) in l.time.iter().zip(&l.failed) {
        let x = t - g;
        if x <= 0.0 {
            // A unit withdrawn before the threshold says nothing.
            if *failed {
                return f64::NEG_INFINITY;
            }
            continue;
        }
        let (f, r) = standard(model, (x.ln() - m) / s);
        sum += if *failed { f - s.ln() - x.ln() } else { r };
    }
    if sum.is_finite() { sum } else { f64::NEG_INFINITY }
}

fn gradient(f: &dyn Fn(&[f64]) -> f64, x: &[f64], h: &[f64]) -> Vec<f64> {
    (0..x.len())
        .map(|i| {
            let at = |d: f64| { let mut y = x.to_vec(); y[i] += d * h[i]; f(&y) };
            (8.0 * (at(1.0) - at(-1.0)) - (at(2.0) - at(-2.0))) / (12.0 * h[i])
        })
        .collect()
}

fn hessian(f: &dyn Fn(&[f64]) -> f64, x: &[f64], h: &[f64]) -> Vec<Vec<f64>> {
    let columns: Vec<Vec<f64>> = (0..x.len())
        .map(|j| {
            let at = |d: f64| { let mut y = x.to_vec(); y[j] += d * h[j]; gradient(f, &y, h) };
            let (a, b, c, d) = (at(1.0), at(-1.0), at(2.0), at(-2.0));
            (0..x.len()).map(|i| (8.0 * (a[i] - b[i]) - (c[i] - d[i])) / (12.0 * h[j])).collect()
        })
        .collect();
    (0..x.len()).map(|i| (0..x.len()).map(|j| (columns[i][j] + columns[j][i]) / 2.0).collect()).collect()
}

/// Inverse of a small positive definite matrix.
fn inverse(a: &[Vec<f64>]) -> Option<Vec<Vec<f64>>> {
    let n = a.len();
    let mut m: Vec<Vec<f64>> = a.iter().enumerate().map(|(i, r)| r.iter().copied().chain((0..n).map(|j| if i == j { 1.0 } else { 0.0 })).collect()).collect();
    for k in 0..n {
        // Every pivot of a positive definite matrix is positive.
        if !(m[k][k] > 0.0 && m[k][k].is_finite()) {
            return None;
        }
        let d = m[k][k];
        m[k].iter_mut().for_each(|v| *v /= d);
        for r in 0..n {
            if r != k {
                let f = m[r][k];
                for c in 0..2 * n {
                    m[r][c] -= f * m[k][c];
                }
            }
        }
    }
    Some(m.into_iter().map(|r| r[n..].to_vec()).collect())
}

/// `None` when the likelihood has no maximum, which happens to the threshold.
pub fn fit(model: Model, l: &Lives) -> Option<Fit> {
    let d = l.failures();
    let least = l.time.iter().zip(&l.failed).filter(|(_, f)| **f).map(|(t, _)| *t).fold(f64::INFINITY, f64::min);
    if d == 0 || least <= 0.0 || (model != Model::Exponential && d < 2) {
        return None;
    }
    if model == Model::Exponential {
        let total: f64 = l.time.iter().sum();
        let th = vec![(total / d as f64).ln()];
        return Some(Fit { model, log_likelihood: likelihood(model, l, &th), theta: th, covariance: Some(vec![vec![1.0 / d as f64]]) });
    }
    let logs: Vec<f64> = l.time.iter().zip(&l.failed).filter(|(t, _)| **t > 0.0).map(|(t, _)| t.ln()).collect();
    let mean = logs.iter().sum::<f64>() / logs.len() as f64;
    let sd = (logs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / logs.len() as f64).sqrt();
    if sd <= 1e-9 {
        return None;
    }
    let best = |g: Option<f64>, start: &[f64]| {
        let f = |x: &[f64]| { let mut y = x.to_vec(); y.extend(g); -likelihood(model, l, &y) };
        nelder_mead(f, start, &[0.3, 0.3], 2_000, 1e-13)
    };
    let mut th = best((model == Model::Weibull3).then_some(0.0), &[mean + 0.3 * sd, (0.8 * sd).ln()]).x;
    if model == Model::Weibull3 {
        // Profile of the threshold: the likelihood grows without limit next to
        // the first failure, so only an interior maximum is acceptable.
        let shares: Vec<f64> = (0..40).map(|i| 1.0 - (1.0 - f64::from(i) / 40.0).powi(2)).collect();
        let mut path: Vec<(f64, Vec<f64>, f64)> = vec![];
        for s in &shares {
            let m = best(Some(s * least), &path.last().map_or(th.clone(), |p| p.1.clone()));
            path.push((s * least, m.x, -m.value));
        }
        let top = (1..path.len() - 1).filter(|i| path[*i].2 > path[i - 1].2 && path[*i].2 >= path[i + 1].2).max_by(|a, b| path[*a].2.total_cmp(&path[*b].2))?;
        th = path[top].1.clone();
        th.push(path[top].0);
        let step = path[top + 1].0 - path[top].0;
        th = nelder_mead(|x| -likelihood(model, l, x), &th, &[0.05, 0.05, step / 2.0], 6_000, 1e-14).x;
    }
    let f = |x: &[f64]| likelihood(model, l, x);
    // Steps small against the distance to the first failure.
    let h: Vec<f64> = (0..th.len()).map(|i| if i == 2 { ((least - th[2]) * 0.02).min(1e-3 * least) } else { 1e-3 }).collect();
    let info = |x: &[f64]| hessian(&f, x, &h).into_iter().map(|r| r.into_iter().map(|v| -v).collect()).collect::<Vec<Vec<f64>>>();
    let mut covariance = inverse(&info(&th));
    for _ in 0..6 {
        let Some(v) = &covariance else { break };
        let g = gradient(&f, &th, &h);
        let next: Vec<f64> = (0..th.len()).map(|i| th[i] + v[i].iter().zip(&g).map(|(a, b)| a * b).sum::<f64>()).collect();
        if !(f(&next) >= f(&th) - 1e-9) {
            break;
        }
        let moved = next.iter().zip(&th).map(|(a, b)| (a - b).abs() / b.abs().max(1.0)).fold(0.0, f64::max);
        th = next;
        covariance = inverse(&info(&th));
        if moved < 1e-12 {
            break;
        }
    }
    Some(Fit { model, log_likelihood: f(&th), theta: th, covariance })
}

impl Fit {
    pub fn aic(&self) -> f64 {
        2.0 * self.model.parameters() as f64 - 2.0 * self.log_likelihood
    }

    /// Estimate and standard error of a function of the parameters.
    fn delta(&self, f: &dyn Fn(&[f64]) -> f64) -> (f64, f64) {
        let h: Vec<f64> = self.theta.iter().map(|t| 1e-4 * t.abs().clamp(1.0, 1e4)).collect();
        let v = self.covariance.as_ref().map_or(f64::NAN, |c| {
            let g = gradient(f, &self.theta, &h);
            g.iter().enumerate().map(|(i, a)| a * g.iter().zip(&c[i]).map(|(b, c)| b * c).sum::<f64>()).sum()
        });
        (f(&self.theta), v.max(0.0).sqrt())
    }

    /// Interval of a positive quantity through its logarithm.
    fn positive(&self, z: f64, f: &dyn Fn(&[f64]) -> f64) -> [f64; 3] {
        let (e, s) = self.delta(&|th| f(th).ln());
        [e.exp(), (e - z * s).exp(), (e + z * s).exp()]
    }

    /// Named parameters with their intervals.
    pub fn named(&self, z: f64) -> Vec<(&'static str, [f64; 3])> {
        let model = self.model;
        let scale = move |th: &[f64]| unpack(model, th).0.exp();
        let shape = move |th: &[f64]| 1.0 / unpack(model, th).1;
        match model {
            Model::Exponential => vec![(t!("Media"), self.positive(z, &scale))],
            Model::Lognormal => {
                let (m, s) = self.delta(&|th| th[0]);
                vec![(t!("Media de los logaritmos"), [m, m - z * s, m + z * s]), (t!("Desviación de los logaritmos"), self.positive(z, &|th| th[1].exp()))]
            }
            _ => {
                let mut out = vec![(t!("Forma (β)"), self.positive(z, &shape)), (t!("Escala (η)"), self.positive(z, &scale))];
                if model == Model::Weibull3 {
                    let (g, s) = self.delta(&|th| th[2]);
                    out.push((t!("Umbral (γ)"), [g, (g - z * s).max(0.0), g + z * s]));
                }
                out
            }
        }
    }

    pub fn percentile(&self, z: f64, p: f64) -> [f64; 3] {
        let (model, at) = (self.model, position(self.model, p));
        self.positive(z, &move |th| { let (m, s, g) = unpack(model, th); g + (m + s * at).exp() })
    }

    /// Probability of surviving a time.
    pub fn reliability(&self, z: f64, time: f64) -> [f64; 3] {
        let (_, _, g) = unpack(self.model, &self.theta);
        if time <= g {
            return [1.0; 3];
        }
        let model = self.model;
        let (e, s) = self.delta(&move |th| { let (m, s, g) = unpack(model, th); ((time - g).max(1e-300).ln() - m) / s });
        [e, e + z * s, e - z * s].map(|v| standard(model, v).1.exp())
    }

    pub fn mean(&self, z: f64) -> [f64; 3] {
        let model = self.model;
        let f = move |th: &[f64]| {
            let (m, s, g) = unpack(model, th);
            g + match model {
                Model::Lognormal => (m + s * s / 2.0).exp(),
                Model::Loglogistic if s >= 1.0 => f64::INFINITY,
                Model::Loglogistic => (m + ln_gamma(1.0 + s) + ln_gamma(1.0 - s)).exp(),
                _ => (m + ln_gamma(1.0 + s)).exp(),
            }
        };
        if f(&self.theta).is_finite() { self.positive(z, &f) } else { [f64::INFINITY, f64::NAN, f64::NAN] }
    }

    /// Failures per unit of time among the survivors.
    fn hazard(&self, time: f64) -> f64 {
        let (m, s, g) = unpack(self.model, &self.theta);
        let x = time - g;
        if x <= 0.0 {
            return 0.0;
        }
        let (f, r) = standard(self.model, (x.ln() - m) / s);
        (f - r).exp() / (s * x)
    }
}

/// Median ranks of the failures, corrected for the units withdrawn before.
pub fn ranks(l: &Lives) -> Vec<(f64, f64)> {
    let n = l.time.len() as f64;
    let mut order: Vec<usize> = (0..l.time.len()).collect();
    order.sort_by(|a, b| l.time[*a].total_cmp(&l.time[*b]).then(l.failed[*b].cmp(&l.failed[*a])));
    let mut rank = 0.0;
    let mut out = vec![];
    for (i, k) in order.iter().enumerate() {
        if l.failed[*k] {
            rank += (n + 1.0 - rank) / (1.0 + n - i as f64);
            out.push((l.time[*k], (rank - 0.3) / (n + 0.4)));
        }
    }
    out
}

/// Round values between two decimal logarithms.
pub fn powers((lo, hi): (f64, f64)) -> Vec<Tick> {
    let steps: [&[f64]; 4] = [&[1.0], &[1.0, 2.0, 5.0], &[1.0, 1.5, 2.0, 3.0, 4.0, 5.0, 7.0], &[1.0, 1.2, 1.4, 1.6, 1.8, 2.0, 2.2, 2.5, 3.0, 3.5, 4.0, 4.5, 5.0, 5.5, 6.0, 7.0, 8.0, 9.0]];
    let mut out = vec![];
    for s in steps {
        out = (lo.floor() as i32..=hi.ceil() as i32)
            .flat_map(|e| s.iter().map(move |m| m * 10f64.powi(e)))
            .filter(|v| v.log10() >= lo && v.log10() <= hi)
            .map(|v| Tick { value: v.log10(), label: trimmed(v) })
            .collect();
        if out.len() >= 4 {
            break;
        }
    }
    out
}

pub fn life(table: &Table, p: &LifeParams) -> Result<AnalysisResult> {
    if !(0.5..1.0).contains(&p.confidence) {
        return Err(StatError::invalid(t!("La confianza debe estar entre 0,5 y 1.")));
    }
    if p.percentiles.iter().any(|v| !(*v > 0.0 && *v < 100.0)) || p.times.iter().any(|v| !(*v >= 0.0)) {
        return Err(StatError::invalid(t!("Los porcentajes deben estar entre 0 y 100, y los tiempos no pueden ser negativos.")));
    }
    let groups = read(table, &p.time, p.status.as_ref(), p.failed.as_ref(), p.group.as_ref())?;
    if groups.iter().any(|g| g.time.iter().any(|t| *t <= 0.0)) {
        return Err(StatError::invalid(tf!("Los tiempos de «{}» deben ser mayores que cero para ajustar una distribución de vida.", p.time)));
    }
    let model = p.distribution;
    let label = |g: &Lives| if g.name.is_empty() { t!("Todos").to_string() } else { g.name.clone() };
    let fits = groups
        .iter()
        .map(|g| {
            fit(model, g).ok_or_else(|| {
                StatError::invalid(if model == Model::Weibull3 { tf!("Los datos de «{}» no permiten estimar un tiempo mínimo antes del primer fallo: usa la Weibull de 2 parámetros.", label(g)) } else { tf!("«{}» necesita al menos dos fallos en tiempos distintos.", label(g)) })
            })
        })
        .collect::<Result<Vec<Fit>>>()?;
    let z = norm_quantile(0.5 + p.confidence / 2.0);
    let level = pct(p.confidence, 0);
    let (low, high) = (tf!("IC {} inf.", level), tf!("IC {} sup.", level));
    let several = groups.len() > 1;
    let mut out = AnalysisResult::new(Module::Stats, tf!("Vida útil · {}", p.time));
    out.subtitle = p.group.as_ref().map_or_else(|| model.label().to_string(), |g| tf!("{} por {}", model.label(), g));
    let cell = |v: f64| if v.is_finite() { Cell::from(v) } else { Cell::Null };

    let mut par = ResultTable::new("parameters", t!("Parámetros"), &[(t!("Grupo"), Nf::Auto), (t!("Parámetro"), Nf::Auto), (t!("Estimación"), Nf::Auto), (&low, Nf::Auto), (&high, Nf::Auto)]);
    let mut perc = ResultTable::new("percentiles", t!("Percentiles de vida"), &[(t!("Grupo"), Nf::Auto), (t!("% de fallos"), Nf::Auto), (t!("Tiempo"), Nf::Auto), (&low, Nf::Auto), (&high, Nf::Auto)]);
    let mut rel = ResultTable::new("reliability", t!("Fiabilidad en cada tiempo"), &[(t!("Grupo"), Nf::Auto), (t!("Tiempo"), Nf::Auto), (t!("Sobrevive"), Nf::Percent), (&low, Nf::Percent), (&high, Nf::Percent)]);
    for (g, f) in groups.iter().zip(&fits) {
        for (n, v) in f.named(z).into_iter().chain([(t!("Vida media (MTBF)"), f.mean(z))]) {
            par.push(vec![label(g).into(), n.into(), cell(v[0]), cell(v[1]), cell(v[2])]);
        }
        for q in &p.percentiles {
            let v = f.percentile(z, q / 100.0);
            perc.push(vec![label(g).into(), (*q).into(), cell(v[0]), cell(v[1]), cell(v[2])]);
        }
        for t in &p.times {
            let v = f.reliability(z, *t);
            rel.push(vec![label(g).into(), (*t).into(), cell(v[0]), cell(v[1]), cell(v[2])]);
        }
    }
    // The other distributions, with the same data.
    let mut all = ResultTable::new("distributions", t!("Comparación de distribuciones"), &[(t!("Distribución"), Nf::Auto), (t!("Parámetros"), Nf::Integer), (t!("Log-verosimilitud"), Nf::Auto), ("AIC", Nf::Auto)]);
    let mut ranking: Vec<(Model, f64, f64)> = Model::ALL
        .into_iter()
        .filter_map(|m| {
            let l = groups.iter().map(|g| fit(m, g).map(|f| f.log_likelihood)).sum::<Option<f64>>()?;
            Some((m, l, 2.0 * (m.parameters() * groups.len()) as f64 - 2.0 * l))
        })
        .collect();
    ranking.sort_by(|a, b| a.2.total_cmp(&b.2));
    for (m, l, a) in &ranking {
        all.push(vec![m.label().into(), (m.parameters() * groups.len()).into(), (*l).into(), (*a).into()]);
    }
    let n: usize = groups.iter().map(|g| g.time.len()).sum();
    let d: usize = groups.iter().map(Lives::failures).sum();

    if !several {
        let f = &fits[0];
        for (n, v) in f.named(z) {
            out.metrics.push(Metric::new(n, n, v[0]));
        }
        let m = f.mean(z);
        let b10 = f.percentile(z, 0.1);
        if m[0].is_finite() {
            out.metrics.push(Metric::new("mtbf", t!("Vida media (MTBF)"), m[0]));
            out.interpretation.push(tf!("La vida media estimada es {} (entre {} y {}) y el 10 % de las unidades falla antes de {}.", auto(m[0]), auto(m[1]), auto(m[2]), auto(b10[0])));
        }
        out.metrics.push(Metric::new("b10", "B10", b10[0]));
    }
    if matches!(model, Model::Weibull | Model::Weibull3) {
        for (g, f) in groups.iter().zip(&fits) {
            let b = f.named(z)[0].1;
            let text = if b[1] > 1.0 { tf!("β = {}: el riesgo de fallo crece con el tiempo (desgaste), así que el mantenimiento preventivo tiene sentido.", num(b[0], 2)) } else if b[2] < 1.0 { tf!("β = {}: el riesgo de fallo baja con el tiempo (fallos tempranos); conviene un rodaje o revisar la fabricación.", num(b[0], 2)) } else { tf!("β = {}: el riesgo es compatible con uno constante (fallos al azar); sustituir por antigüedad no ayuda.", num(b[0], 2)) };
            out.interpretation.push(if several { format!("{}: {text}", label(g)) } else { text });
        }
    }
    if several {
        let joined = Lives { name: String::new(), time: groups.iter().flat_map(|g| g.time.clone()).collect(), failed: groups.iter().flat_map(|g| g.failed.clone()).collect() };
        if let Some(one) = fit(model, &joined) {
            let stat = (2.0 * (fits.iter().map(|f| f.log_likelihood).sum::<f64>() - one.log_likelihood)).max(0.0);
            let df = (model.parameters() * (groups.len() - 1)) as f64;
            let q = chi2_sf(stat, df);
            out.metrics.push(Metric::new("p", t!("Valor p entre grupos"), q).format(Nf::PValue));
            let mut c = ResultTable::new("comparison", t!("Igualdad de los grupos (razón de verosimilitudes)"), &[("χ²", Nf::Auto), (t!("gl"), Nf::Integer), (t!("Valor p"), Nf::PValue)]);
            c.push(vec![stat.into(), df.into(), q.into()]);
            out.tables.push(c);
            let best = (0..groups.len()).max_by(|a, b| fits[*a].percentile(z, 0.1)[0].total_cmp(&fits[*b].percentile(z, 0.1)[0])).unwrap_or(0);
            out.interpretation.insert(0, if q < 1.0 - p.confidence { tf!("Los grupos no tienen la misma vida ({}). El que tarda más en llegar al 10 % de fallos es {}.", p_value(q), label(&groups[best])) } else { tf!("No hay pruebas de que los grupos tengan vidas distintas ({}).", p_value(q)) });
        }
        for (g, f) in groups.iter().zip(&fits).take(4) {
            out.metrics.push(Metric::new(&format!("b10:{}", g.name), &format!("B10 · {}", label(g)), f.percentile(z, 0.1)[0]));
        }
    }
    out.metrics.push(Metric::new("failures", t!("Fallos"), d).format(Nf::Integer));
    out.metrics.push(Metric::new("censored", t!("Censurados"), (n - d) as f64 / n as f64).format(Nf::Percent));

    // Checks: other distributions, amount of failures and extrapolation.
    if let (Some(first), Some(own)) = (ranking.first(), ranking.iter().find(|r| r.0 == model)) {
        out.assumptions.push(if own.2 - first.2 > 4.0 {
            let mut c = note("distribution", t!("Distribución adecuada"), Status::Warn, tf!("{} describe mejor estos datos (AIC {} frente a {}).", first.0.label(), num(first.2, 1), num(own.2, 1)));
            c.action = Some(stataxis_core::QuickAction { label: t!("Usar esa distribución").into(), kind: "quality.life".into(), params: serde_json::json!({ "distribution": first.0 }), filter: None });
            c
        } else {
            note("distribution", t!("Distribución adecuada"), Status::Ok, t!("Ninguna de las otras distribuciones se ajusta claramente mejor.").into())
        });
    }
    let few = groups.iter().map(Lives::failures).min().unwrap_or(0);
    out.assumptions.push(if few < 10 { note("failures", t!("Fallos suficientes"), Status::Warn, tf!("El grupo con menos fallos tiene {}: con menos de diez los intervalos son aproximados.", few)) } else { note("failures", t!("Fallos suficientes"), Status::Ok, t!("Todos los grupos tienen al menos diez fallos.").into()) });
    if fits.iter().any(|f| f.covariance.is_none()) {
        out.assumptions.push(note("intervals", t!("Intervalos de confianza"), Status::Warn, t!("La verosimilitud es casi plana y los intervalos no se han podido calcular.").into()));
    }
    let last = groups.iter().flat_map(|g| &g.time).copied().fold(0.0, f64::max);
    let beyond = fits.iter().any(|f| p.percentiles.iter().any(|q| f.percentile(z, q / 100.0)[0] > last)) || p.times.iter().any(|t| *t > last);
    if beyond {
        out.assumptions.push(note("extrapolation", t!("Dentro de lo observado"), Status::Warn, tf!("Algunos resultados quedan más allá del último tiempo observado ({}): dependen por completo de la distribución elegida.", auto(last))));
    }

    // Probability paper: a straight line if the distribution is right.
    let mut points = vec![];
    let mut lines = vec![];
    let mut extremes = (f64::INFINITY, f64::NEG_INFINITY);
    for (g, f) in groups.iter().zip(&fits) {
        let threshold = unpack(model, &f.theta).2;
        let r: Vec<(f64, f64)> = ranks(g).into_iter().filter(|r| r.0 > threshold).collect();
        let x: Vec<f64> = r.iter().map(|r| (r.0 - threshold).log10()).collect();
        let y: Vec<f64> = r.iter().map(|r| position(model, r.1)).collect();
        for v in &y {
            extremes = (extremes.0.min(*v), extremes.1.max(*v));
        }
        let (m, s, _) = unpack(model, &f.theta);
        let ends = [y.iter().copied().fold(f64::INFINITY, f64::min), y.iter().copied().fold(f64::NEG_INFINITY, f64::max)];
        points.push(PointSet::new(&if several { label(g) } else { t!("Fallos").to_string() }, &x, &y));
        lines.push(LineSeries::new(&if several { tf!("Ajuste · {}", label(g)) } else { t!("Ajuste").to_string() }, &ends.map(|v| (m + s * v) / std::f64::consts::LN_10), &ends));
    }
    let axis = if model == Model::Weibull3 { tf!("{} menos el umbral", p.time) } else { p.time.clone() };
    let reach = points.iter().flat_map(|s: &PointSet| s.x.iter()).chain(lines.iter().flat_map(|l: &LineSeries| l.x.iter())).fold((f64::INFINITY, f64::NEG_INFINITY), |r, x| (r.0.min(*x), r.1.max(*x)));
    let mut paper = Chart::new("paper", tf!("Papel probabilístico · {}", model.label()), ChartData::Scatter { points, lines, bands: vec![], markers: vec![], vectors: vec![] }).labels(&axis, t!("% de fallos"));
    let margin = 0.12 * (extremes.1 - extremes.0).max(0.5);
    paper.y_ticks = [0.001, 0.005, 0.01, 0.02, 0.05, 0.1, 0.2, 0.4, 0.632, 0.8, 0.9, 0.95, 0.99, 0.999]
        .into_iter()
        .map(|q| (position(model, q), q))
        .filter(|(v, _)| *v >= extremes.0 - margin && *v <= extremes.1 + margin)
        .map(|(value, q)| Tick { value, label: num(100.0 * q, usize::from((1000.0 * q).round() % 10.0 != 0.0)) })
        .collect();
    paper.x_ticks = powers(reach);
    out.charts.push(paper);

    let end = fits.iter().map(|f| f.percentile(z, 0.995)[0]).fold(last, |a, b| if b.is_finite() { a.max(b.min(1.6 * last)) } else { a });
    let grid: Vec<f64> = (0..=160).map(|i| end * f64::from(i) / 160.0).collect();
    let mut series = vec![];
    let mut bands = vec![];
    let mut seen = vec![];
    for (g, f) in groups.iter().zip(&fits) {
        let r: Vec<[f64; 3]> = grid.iter().map(|t| f.reliability(z, *t).map(|v| 100.0 * v)).collect();
        let pick = |k: usize| r.iter().map(|v| v[k]).collect::<Vec<f64>>();
        series.push(LineSeries::new(&if several { label(g) } else { model.label().to_string() }, &grid, &pick(0)));
        if groups.len() <= 3 && f.covariance.is_some() {
            bands.push(Band::new(&if several { tf!("IC {} · {}", level, label(g)) } else { tf!("IC {}", level) }, &grid, &pick(1), &pick(2)));
        }
        let km = kaplan_meier(&g.time, &g.failed, p.confidence);
        seen.push((std::iter::once(0.0).chain(km.iter().map(|s| s.time)).collect::<Vec<_>>(), std::iter::once(100.0).chain(km.iter().map(|s| 100.0 * s.survival)).collect::<Vec<_>>(), label(g)));
    }
    if !several {
        series.push(LineSeries::new("Kaplan-Meier", &seen[0].0, &seen[0].1).step().dashed());
    }
    let markers = p.times.iter().map(|t| Marker::x(*t, &auto(*t))).collect();
    out.charts.push(Chart::new("reliability", t!("Fiabilidad"), ChartData::Line { series, bands, points: vec![], markers, x_axis: Default::default() }).labels(&p.time, t!("% que sobrevive")));
    let start = grid[2];
    let hazard = groups.iter().zip(&fits).map(|(g, f)| LineSeries::new(&if several { label(g) } else { model.label().to_string() }, &grid[2..], &grid[2..].iter().map(|t| f.hazard(t.max(start))).collect::<Vec<_>>())).collect();
    out.charts.push(Chart::new("hazard", t!("Ritmo de fallos"), ChartData::Line { series: hazard, bands: vec![], points: vec![], markers: vec![], x_axis: Default::default() }).labels(&p.time, t!("Fallos por unidad de tiempo")));
    out.tables.insert(0, par);
    out.tables.insert(1, perc);
    if !p.times.is_empty() {
        out.tables.insert(2, rel);
    }
    out.tables.push(all);
    Ok(out)
}
