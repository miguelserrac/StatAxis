//! Survival without assuming a distribution: Kaplan-Meier curves and the
//! tests that compare them.

use super::control::note;
use crate::dist::{chi2_sf, norm_quantile};
use crate::linalg::solve;
use faer::Mat;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::format::{auto, num, p_value, pct};
use stataxis_core::{t, tf, AnalysisResult, Band, Cell, Chart, ChartData, LineSeries, Marker, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, StatError, Status, Table};

fn default_confidence() -> f64 {
    0.95
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SurvivalParams {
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
    #[serde(default = "default_confidence")]
    pub confidence: f64,
}

/// Times of one group and whether each one ended in a failure.
#[derive(Debug, Clone)]
pub struct Lives {
    pub name: String,
    pub time: Vec<f64>,
    pub failed: Vec<bool>,
}

impl Lives {
    pub fn failures(&self) -> usize {
        self.failed.iter().filter(|f| **f).count()
    }
}

pub(super) fn read(table: &Table, time: &str, status: Option<&String>, failed: Option<&String>, group: Option<&String>) -> Result<Vec<Lives>> {
    let v = table.numeric(time)?;
    let status = match status {
        None => None,
        Some(s) => {
            let f = table.factor(s)?;
            let value = failed.filter(|v| !v.is_empty()).ok_or_else(|| StatError::invalid(tf!("Indica qué valor de «{}» significa fallo.", s)))?;
            let at = f.levels.iter().position(|l| l == value).ok_or_else(|| StatError::invalid(tf!("«{}» no aparece en «{}».", value, s)))?;
            Some((f, at))
        }
    };
    let group = group.map(|g| table.factor(g)).transpose()?;
    let names = group.as_ref().map_or_else(|| vec![String::new()], |g| g.levels.clone());
    let mut out: Vec<Lives> = names.into_iter().map(|name| Lives { name, time: vec![], failed: vec![] }).collect();
    for (i, t) in v.iter().enumerate().filter(|(_, t)| t.is_finite()) {
        let Some(g) = group.as_ref().map_or(Some(0), |g| g.codes[i]) else { continue };
        let event = match &status {
            None => true,
            Some((f, at)) => match f.codes[i] {
                None => continue,
                Some(c) => c == *at,
            },
        };
        if *t < 0.0 {
            return Err(StatError::invalid(tf!("«{}» tiene tiempos negativos.", time)));
        }
        out[g].time.push(*t);
        out[g].failed.push(event);
    }
    out.retain(|l| !l.time.is_empty());
    if out.iter().all(|l| l.failures() == 0) {
        return Err(StatError::invalid(t!("No hay ningún fallo: sin fallos no se puede estimar la duración.")));
    }
    if out.len() > 12 {
        return Err(StatError::invalid(t!("Hay demasiados grupos: usa una columna con 12 como mucho.")));
    }
    Ok(out)
}

/// One time with failures or withdrawals.
#[derive(Debug, Clone)]
pub struct Step {
    pub time: f64,
    pub at_risk: usize,
    pub failures: usize,
    pub censored: usize,
    pub survival: f64,
    pub error: f64,
    pub low: f64,
    pub high: f64,
    /// Nelson-Aalen cumulative hazard.
    pub hazard: f64,
}

pub fn kaplan_meier(time: &[f64], failed: &[bool], confidence: f64) -> Vec<Step> {
    let z = norm_quantile(0.5 + confidence / 2.0);
    let mut order: Vec<usize> = (0..time.len()).collect();
    order.sort_by(|a, b| time[*a].total_cmp(&time[*b]));
    let (mut s, mut g, mut h) = (1.0, 0.0, 0.0);
    let mut out: Vec<Step> = vec![];
    let mut i = 0;
    while i < order.len() {
        let t = time[order[i]];
        let tied = order[i..].iter().take_while(|k| time[**k] == t).count();
        let d = order[i..i + tied].iter().filter(|k| failed[**k]).count();
        let n = order.len() - i;
        s *= 1.0 - d as f64 / n as f64;
        g += if d < n { d as f64 / (n as f64 * (n - d) as f64) } else { 0.0 };
        h += d as f64 / n as f64;
        // Interval of the logarithm of the cumulative hazard.
        let (low, high) = if s > 0.0 && s < 1.0 {
            let w = z * g.sqrt() / s.ln();
            (s.powf((-w).exp()), s.powf(w.exp()))
        } else {
            (s, s)
        };
        out.push(Step { time: t, at_risk: n, failures: d, censored: tied - d, survival: s, error: s * g.sqrt(), low, high, hazard: h });
        i += tied;
    }
    out
}

/// First time at which a curve goes down to a level.
pub fn reached(steps: &[Step], level: f64, curve: fn(&Step) -> f64) -> f64 {
    steps.iter().find(|s| curve(s) <= level + 1e-12).map_or(f64::INFINITY, |s| s.time)
}

/// Mean life up to the last time observed.
pub fn restricted_mean(steps: &[Step]) -> f64 {
    let (mut area, mut t, mut s) = (0.0, 0.0, 1.0);
    for k in steps {
        area += s * (k.time - t);
        (t, s) = (k.time, k.survival);
    }
    area
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weights {
    LogRank,
    Wilcoxon,
    TaroneWare,
}

/// Weighted log-rank test: statistic, p-value, observed and expected failures.
pub fn compare(groups: &[Lives], weights: Weights) -> Result<(f64, f64, Vec<(f64, f64)>)> {
    let k = groups.len();
    let mut times: Vec<f64> = groups.iter().flat_map(|g| g.time.iter().zip(&g.failed).filter(|(_, f)| **f).map(|(t, _)| *t)).collect();
    times.sort_by(f64::total_cmp);
    times.dedup();
    let mut gap = vec![0.0; k];
    let mut count = vec![(0.0, 0.0); k];
    let mut v = Mat::<f64>::zeros(k, k);
    for t in times {
        let n: Vec<f64> = groups.iter().map(|g| g.time.iter().filter(|x| **x >= t).count() as f64).collect();
        let d: Vec<f64> = groups.iter().map(|g| g.time.iter().zip(&g.failed).filter(|(x, f)| **x == t && **f).count() as f64).collect();
        let (nt, dt) = (n.iter().sum::<f64>(), d.iter().sum::<f64>());
        let w = match weights {
            Weights::LogRank => 1.0,
            Weights::Wilcoxon => nt,
            Weights::TaroneWare => nt.sqrt(),
        };
        for i in 0..k {
            let e = n[i] * dt / nt;
            gap[i] += w * (d[i] - e);
            count[i].0 += d[i];
            count[i].1 += e;
            if nt > 1.0 {
                for j in 0..k {
                    let same = if i == j { 1.0 } else { 0.0 };
                    v[(i, j)] += w * w * dt * (nt - dt) / (nt - 1.0) * n[i] / nt * (same - n[j] / nt);
                }
            }
        }
    }
    let small = Mat::from_fn(k - 1, k - 1, |i, j| v[(i, j)]);
    let b = Mat::from_fn(k - 1, 1, |i, _| gap[i]);
    let x = solve(small.as_ref(), b.as_ref(), t!("la comparación de curvas"))?;
    let stat: f64 = (0..k - 1).map(|i| x[(i, 0)] * b[(i, 0)]).sum();
    Ok((stat, chi2_sf(stat, k as f64 - 1.0), count))
}

/// Whether two survival curves cross away from their ends.
fn cross(a: &[Step], b: &[Step]) -> bool {
    let at = |s: &[Step], t: f64| s.iter().take_while(|k| k.time <= t).last().map_or(1.0, |k| k.survival);
    let end = a.last().map_or(0.0, |s| s.time).min(b.last().map_or(0.0, |s| s.time));
    let gaps: Vec<f64> = a.iter().chain(b).map(|s| s.time).filter(|t| *t <= end).map(|t| at(a, t) - at(b, t)).collect();
    gaps.iter().any(|g| *g > 0.08) && gaps.iter().any(|g| *g < -0.08)
}

pub fn survival(table: &Table, p: &SurvivalParams) -> Result<AnalysisResult> {
    if !(0.5..1.0).contains(&p.confidence) {
        return Err(StatError::invalid(t!("La confianza debe estar entre 0,5 y 1.")));
    }
    let groups = read(table, &p.time, p.status.as_ref(), p.failed.as_ref(), p.group.as_ref())?;
    let label = |g: &Lives| if g.name.is_empty() { t!("Todos").to_string() } else { g.name.clone() };
    let steps: Vec<Vec<Step>> = groups.iter().map(|g| kaplan_meier(&g.time, &g.failed, p.confidence)).collect();
    let level = pct(p.confidence, 0);
    let mut out = AnalysisResult::new(Module::Stats, tf!("Supervivencia · {}", p.time));
    out.subtitle = p.group.as_ref().map(|g| tf!("Por {}", g)).unwrap_or_default();

    let missing = |v: f64| if v.is_finite() { Cell::from(v) } else { Cell::Null };
    let mut sum = ResultTable::new("summary", t!("Resumen"), &[(t!("Grupo"), Nf::Auto), ("n", Nf::Integer), (t!("Fallos"), Nf::Integer), (t!("Censurados"), Nf::Integer), (t!("Mediana"), Nf::Auto), (&tf!("IC {} inf.", level), Nf::Auto), (&tf!("IC {} sup.", level), Nf::Auto), (t!("Percentil 10"), Nf::Auto), (t!("Media restringida"), Nf::Auto), (t!("Hasta"), Nf::Auto)]);
    for (g, s) in groups.iter().zip(&steps) {
        let d = g.failures();
        sum.push(vec![label(g).into(), g.time.len().into(), d.into(), (g.time.len() - d).into(), missing(reached(s, 0.5, |s| s.survival)), missing(reached(s, 0.5, |s| s.low)), missing(reached(s, 0.5, |s| s.high)), missing(reached(s, 0.9, |s| s.survival)), restricted_mean(s).into(), s.last().map_or(0.0, |s| s.time).into()]);
    }
    let mut km = ResultTable::new("curve", t!("Estimación de Kaplan-Meier"), &[(t!("Grupo"), Nf::Auto), (t!("Tiempo"), Nf::Auto), (t!("En riesgo"), Nf::Integer), (t!("Fallos"), Nf::Integer), (t!("Censurados"), Nf::Integer), (t!("Supervivencia"), Nf::Percent), (t!("Error est."), Nf::Auto), (&tf!("IC {} inf.", level), Nf::Percent), (&tf!("IC {} sup.", level), Nf::Percent), (t!("Riesgo acumulado"), Nf::Auto)]);
    for (g, s) in groups.iter().zip(&steps) {
        for k in s {
            km.push(vec![label(g).into(), k.time.into(), k.at_risk.into(), k.failures.into(), k.censored.into(), k.survival.into(), k.error.into(), k.low.into(), k.high.into(), k.hazard.into()]);
        }
    }
    let n: usize = groups.iter().map(|g| g.time.len()).sum();
    let d: usize = groups.iter().map(Lives::failures).sum();
    let middle = |s: &[Step]| reached(s, 0.5, |s| s.survival);
    if groups.len() == 1 {
        let m = middle(&steps[0]);
        out.metrics.push(if m.is_finite() { Metric::new("median", t!("Vida mediana"), m) } else { Metric::new("median", t!("Vida mediana"), t!("No alcanzada")) });
        out.metrics.push(Metric::new("restricted", t!("Media restringida"), restricted_mean(&steps[0])));
        out.interpretation.push(if m.is_finite() {
            tf!("La mitad de las unidades falla antes de {}.", auto(m))
        } else {
            let last = &steps[0][steps[0].len() - 1];
            tf!("Al terminar la observación ({}) sobrevive el {}: la vida mediana es mayor y no se puede estimar sin suponer una distribución.", auto(last.time), pct(last.survival, 1))
        });
    } else {
        let mut tests = ResultTable::new("tests", t!("Comparación de las curvas"), &[(t!("Contraste"), Nf::Auto), (t!("Da más peso a"), Nf::Auto), ("χ²", Nf::Auto), (t!("gl"), Nf::Integer), (t!("Valor p"), Nf::PValue)]);
        let mut main = None;
        for (w, name, what) in [(Weights::LogRank, "Log-rank", t!("Todos los tiempos por igual")), (Weights::Wilcoxon, "Wilcoxon (Gehan-Breslow)", t!("Los fallos tempranos")), (Weights::TaroneWare, "Tarone-Ware", t!("Un término medio"))] {
            let (stat, q, counts) = compare(&groups, w)?;
            tests.push(vec![name.into(), what.into(), stat.into(), (groups.len() - 1).into(), q.into()]);
            if w == Weights::LogRank {
                main = Some((stat, q, counts));
            }
        }
        out.tables.push(tests);
        if let Some((stat, q, counts)) = main {
            out.metrics.push(Metric::new("logrank", t!("χ² de log-rank"), stat));
            out.metrics.push(Metric::new("p", t!("Valor p"), q).format(Nf::PValue));
            let mut e = ResultTable::new("expected", t!("Fallos observados y esperados si las curvas fueran iguales"), &[(t!("Grupo"), Nf::Auto), (t!("Observados"), Nf::Auto), (t!("Esperados"), Nf::Auto), (t!("Razón"), Nf::Auto)]);
            for (g, (o, x)) in groups.iter().zip(&counts) {
                e.push(vec![label(g).into(), (*o).into(), (*x).into(), (o / x).into()]);
            }
            out.tables.push(e);
            let different = q < 1.0 - p.confidence;
            out.interpretation.push(if different { tf!("Las curvas de supervivencia son distintas ({}).", p_value(q)) } else { tf!("No hay pruebas de que las curvas de supervivencia sean distintas ({}).", p_value(q)) });
            let rate = |i: usize| counts[i].0 / counts[i].1;
            let worst = (0..groups.len()).max_by(|a, b| rate(*a).total_cmp(&rate(*b))).unwrap_or(0);
            if groups.len() == 2 && different && rate(1 - worst) > 0.0 {
                out.interpretation.push(tf!("El ritmo de fallos de {} es aproximadamente {} veces el de {}.", label(&groups[worst]), num(rate(worst) / rate(1 - worst), 2), label(&groups[1 - worst])));
            } else if different {
                out.interpretation.push(tf!("El grupo que falla más de lo esperado es {}.", label(&groups[worst])));
            }
        }
        let crossed = (0..steps.len()).any(|i| (i + 1..steps.len()).any(|j| cross(&steps[i], &steps[j])));
        out.assumptions.push(if crossed {
            note("proportional", t!("Curvas que no se cruzan"), Status::Warn, t!("Las curvas se cruzan: log-rank pierde potencia y un solo cociente de riesgos no resume la diferencia. Compara también Wilcoxon.").into())
        } else {
            note("proportional", t!("Curvas que no se cruzan"), Status::Ok, t!("Las curvas no se cruzan de forma clara: el contraste de log-rank es adecuado.").into())
        });
    }
    out.metrics.push(Metric::new("n", t!("Unidades"), n).format(Nf::Integer));
    out.metrics.push(Metric::new("failures", t!("Fallos"), d).format(Nf::Integer));
    out.metrics.push(Metric::new("censored", t!("Censurados"), (n - d) as f64 / n as f64).format(Nf::Percent));
    let few = groups.iter().map(Lives::failures).min().unwrap_or(0);
    out.assumptions.push(if few < 5 { note("failures", t!("Fallos suficientes"), Status::Warn, tf!("Algún grupo tiene muy pocos fallos (el menor número es {}): los intervalos son poco fiables.", few)) } else { note("failures", t!("Fallos suficientes"), Status::Ok, t!("Todos los grupos tienen al menos cinco fallos.").into()) });
    if n > d {
        out.interpretation.push(t!("El método supone que las unidades retiradas sin fallo tenían el mismo riesgo que las demás; los datos no lo pueden comprobar.").into());
    }

    let line = |s: &[Step], f: fn(&Step) -> f64, start: f64| {
        let x: Vec<f64> = std::iter::once(0.0).chain(s.iter().map(|s| s.time)).collect();
        let y: Vec<f64> = std::iter::once(start).chain(s.iter().map(f)).collect();
        (x, y)
    };
    let mut lines = vec![];
    let mut bands = vec![];
    let mut marks = vec![];
    for (g, s) in groups.iter().zip(&steps) {
        let (x, y) = line(s, |s| 100.0 * s.survival, 100.0);
        lines.push(LineSeries::new(&label(g), &x, &y).step());
        if groups.len() <= 3 {
            // A step band: every corner appears twice.
            let twice = |v: &[f64], before: bool| -> Vec<f64> { let mut o = vec![]; for i in 0..v.len() { if i > 0 { o.push(if before { v[i - 1] } else { v[i] }); } o.push(v[i]); } o };
            let (low, high) = (line(s, |s| 100.0 * s.low, 100.0).1, line(s, |s| 100.0 * s.high, 100.0).1);
            bands.push(Band::new(&tf!("IC {} · {}", level, label(g)), &twice(&x, false), &twice(&low, true), &twice(&high, true)));
        }
        let c: Vec<&Step> = s.iter().filter(|s| s.censored > 0).collect();
        marks.extend(c.iter().map(|s| (s.time, 100.0 * s.survival)));
    }
    let points = if marks.is_empty() { vec![] } else { vec![PointSet::new(t!("Censurados"), &marks.iter().map(|m| m.0).collect::<Vec<_>>(), &marks.iter().map(|m| m.1).collect::<Vec<_>>())] };
    out.charts.push(Chart::new("survival", t!("Curva de supervivencia"), ChartData::Line { series: lines, bands, points, markers: vec![Marker::y(50.0, "")], x_axis: Default::default() }).labels(&p.time, t!("% que sobrevive")));
    let series = groups.iter().zip(&steps).map(|(g, s)| { let (x, y) = line(s, |s| s.hazard, 0.0); LineSeries::new(&label(g), &x, &y).step() }).collect();
    out.charts.push(Chart::new("hazard", t!("Riesgo acumulado (Nelson-Aalen)"), ChartData::Line { series, bands: vec![], points: vec![], markers: vec![], x_axis: Default::default() }).labels(&p.time, t!("Riesgo acumulado")));
    if groups.len() > 1 {
        out.interpretation.insert(1, tf!("Vida mediana de cada grupo: {}.", groups.iter().zip(&steps).map(|(g, s)| { let m = middle(s); format!("{} {}", label(g), if m.is_finite() { auto(m) } else { t!("no alcanzada").into() }) }).collect::<Vec<_>>().join("; ")));
    }
    out.tables.insert(0, sum);
    out.tables.push(km);
    Ok(out)
}
