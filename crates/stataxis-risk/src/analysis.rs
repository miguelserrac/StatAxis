//! Monte Carlo analysis: parameters in, displayable result out.

use crate::finance::FINANCE_FUNCTIONS;
use crate::model::{compile, Correlations, Equation, RiskInput, Simulation};
use crate::sampling::SamplingMethod;
use rayon::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::expr::MATH_FUNCTIONS;
use stataxis_core::format::{auto, num, pct};
use stataxis_core::{
    AnalysisResult, AssumptionCheck, Band, BarSeries, Cell, Chart, ChartData, LineSeries, Marker, Metric, Module,
    NumberFormat as Nf, Result, ResultTable, RunContext, Section, StatError, Status,
};
use stataxis_stats::correlation::spearman;
use stataxis_stats::descriptive::{histogram, mean, quantile_sorted, std_dev};

pub const MIN_ITERATIONS: usize = 1_000;
pub const MAX_ITERATIONS: usize = 250_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Goal {
    /// Cuanto mayor, mejor: el riesgo está en la cola inferior.
    #[default]
    Higher,
    /// Cuanto menor, mejor: el riesgo está en la cola superior.
    Lower,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RiskOutput {
    /// Ecuación que se registra como resultado.
    pub name: String,
    /// Texto que se muestra en lugar del nombre.
    #[serde(default)]
    pub label: Option<String>,
    /// Umbral para calcular la probabilidad de superarlo (o de no superarlo).
    #[serde(default)]
    pub threshold: Option<f64>,
    #[serde(default)]
    pub goal: Goal,
}

impl RiskOutput {
    fn title(&self) -> &str {
        self.label.as_deref().filter(|l| !l.trim().is_empty()).unwrap_or(&self.name)
    }
}

fn default_iterations() -> usize {
    10_000
}

/// Modelo de riesgo en tres bloques: entradas inciertas, ecuaciones y salidas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RiskParams {
    pub inputs: Vec<RiskInput>,
    /// Ecuaciones en cualquier orden. Admiten operadores aritméticos y de
    /// comparación y las funciones npv, irr, xirr, mirr, payback, pv, pmt,
    /// min, max, sum, mean, abs, sqrt, log, exp, pow, clamp, round e if.
    pub equations: Vec<Equation>,
    pub outputs: Vec<RiskOutput>,
    #[serde(default)]
    pub correlations: Option<Correlations>,
    /// Entre 1.000 y 250.000.
    #[serde(default = "default_iterations")]
    pub iterations: usize,
    #[serde(default)]
    pub sampling: SamplingMethod,
}

/// Signatures of every function available in the equations.
pub fn function_signatures() -> Vec<&'static str> {
    FINANCE_FUNCTIONS.iter().chain(MATH_FUNCTIONS).map(|f| f.signature).collect()
}

struct OutputStats {
    /// Defined values, ascending.
    sorted: Vec<f64>,
    undefined: usize,
    mean: f64,
    std: f64,
    /// Probability of a favourable result with respect to the threshold.
    favourable: Option<f64>,
    /// `(value at the tail, mean beyond it)` at 95% and 99%.
    tail: [(f64, f64); 2],
}

/// Value of the worst `1 - level` share and the mean beyond it.
fn tail(sorted: &[f64], level: f64, goal: Goal) -> (f64, f64) {
    let k = (((1.0 - level) * sorted.len() as f64).round() as usize).clamp(1, sorted.len());
    match goal {
        Goal::Higher => (quantile_sorted(sorted, 1.0 - level), mean(&sorted[..k])),
        Goal::Lower => (quantile_sorted(sorted, level), mean(&sorted[sorted.len() - k..])),
    }
}

fn output_stats(v: &[f64], o: &RiskOutput) -> Result<OutputStats> {
    let mut sorted: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
    if sorted.len() < v.len() / 50 || sorted.len() < 20 {
        return Err(StatError::invalid(format!(
            "La salida «{}» no está definida en casi ningún escenario. Revisa divisiones por cero, raíces de negativos o flujos sin cambio de signo.",
            o.title()
        )));
    }
    sorted.par_sort_unstable_by(f64::total_cmp);
    let favourable = o.threshold.map(|t| {
        // Undefined scenarios (for example, no payback) are not favourable.
        let below = sorted.partition_point(|x| *x <= t);
        let good = if o.goal == Goal::Higher { sorted.len() - below } else { below };
        good as f64 / v.len() as f64
    });
    Ok(OutputStats {
        undefined: v.len() - sorted.len(),
        mean: mean(&sorted),
        std: std_dev(&sorted),
        favourable,
        tail: [tail(&sorted, 0.95, o.goal), tail(&sorted, 0.99, o.goal)],
        sorted,
    })
}

struct Driver {
    name: String,
    rho: f64,
    share: f64,
    low: f64,
    high: f64,
}

/// Sensitivity of an output to every input, most influential first.
fn drivers(sim: &Simulation, names: &[&str], y: &[f64], ctx: &RunContext) -> Result<Vec<Driver>> {
    let ok: Vec<usize> = (0..y.len()).filter(|i| y[*i].is_finite()).collect();
    let yy: Vec<f64> = ok.iter().map(|i| y[*i]).collect();
    let mut out: Vec<Driver> = sim
        .inputs
        .par_iter()
        .zip(names)
        .map(|(x, name)| {
            ctx.check()?;
            let xx: Vec<f64> = ok.iter().map(|i| x[*i]).collect();
            let rho = spearman(&xx, &yy);
            let mut order: Vec<usize> = (0..xx.len()).collect();
            order.sort_unstable_by(|a, b| xx[*a].total_cmp(&xx[*b]));
            let k = (xx.len() / 10).max(1);
            let avg = |idx: &[usize]| idx.iter().map(|i| yy[*i]).sum::<f64>() / idx.len() as f64;
            Ok(Driver {
                name: (*name).to_string(),
                rho: if rho.is_finite() { rho } else { 0.0 },
                share: 0.0,
                low: avg(&order[..k]),
                high: avg(&order[order.len() - k..]),
            })
        })
        .collect::<Result<_>>()?;
    let total: f64 = out.iter().map(|d| d.rho * d.rho).sum();
    if total > 0.0 {
        out.iter_mut().for_each(|d| d.share = d.rho * d.rho / total);
    }
    out.sort_by(|a, b| b.rho.abs().total_cmp(&a.rho.abs()));
    Ok(out)
}

fn check(key: &str, name: &str, status: Status, statistic: Option<f64>, explanation: String) -> AssumptionCheck {
    AssumptionCheck { key: key.into(), name: name.into(), status, statistic, p_value: None, explanation, action: None }
}

pub fn monte_carlo(p: &RiskParams, ctx: &RunContext) -> Result<AnalysisResult> {
    if !(MIN_ITERATIONS..=MAX_ITERATIONS).contains(&p.iterations) {
        return Err(StatError::invalid("El número de iteraciones debe estar entre 1.000 y 250.000."));
    }
    if p.outputs.is_empty() {
        return Err(StatError::invalid("Elige al menos una ecuación como salida del modelo."));
    }
    let outputs: Vec<String> = p.outputs.iter().map(|o| o.name.trim().to_string()).collect();
    let model = compile(&p.inputs, &p.equations, &outputs)?;
    let sim = model.simulate(&p.inputs, &outputs, p.correlations.as_ref(), p.iterations, p.sampling, ctx)?;
    ctx.progress(0.92, "Resumiendo resultados");
    let input_names: Vec<&str> = p.inputs.iter().map(|i| i.name.as_str()).collect();
    let stats: Vec<OutputStats> = p.outputs.iter().zip(&sim.outputs).map(|(o, v)| ctx.check().and_then(|()| output_stats(v, o))).collect::<Result<_>>()?;
    let sens: Vec<Vec<Driver>> = sim.outputs.iter().map(|y| drivers(&sim, &input_names, y, ctx)).collect::<Result<_>>()?;
    ctx.check()?;

    let (main, s) = (&p.outputs[0], &stats[0]);
    let mut out = AnalysisResult::new(Module::Risk, format!("Simulación de riesgo · {}", main.title()));
    out.subtitle = format!(
        "{} iteraciones · {} · semilla {}",
        num(p.iterations as f64, 0),
        if p.sampling == SamplingMethod::LatinHypercube { "hipercubo latino" } else { "Monte Carlo simple" },
        ctx.seed
    );
    out.metrics = vec![
        Metric::new("mean", &format!("{} medio", main.title()), s.mean),
        Metric::new("p5", "P5", quantile_sorted(&s.sorted, 0.05)),
        Metric::new("p50", "P50", quantile_sorted(&s.sorted, 0.50)),
        Metric::new("p95", "P95", quantile_sorted(&s.sorted, 0.95)),
    ];
    if let (Some(t), Some(f)) = (main.threshold, s.favourable) {
        let sign = if main.goal == Goal::Higher { ">" } else { "≤" };
        out.metrics.push(
            Metric::new("p_threshold", &format!("P({} {sign} {})", main.title(), auto(t)), f)
                .format(Nf::Percent)
                .tone(if f >= 0.8 { Status::Ok } else if f >= 0.5 { Status::Warn } else { Status::Violated }),
        );
    }
    out.metrics.extend([
        Metric::new("var95", "VaR 95 %", loss(s.tail[0].0, main.goal)),
        Metric::new("cvar95", "CVaR 95 %", loss(s.tail[0].1, main.goal)),
        Metric::new("cvar99", "CVaR 99 %", loss(s.tail[1].1, main.goal)),
    ]);

    summary_tables(&mut out, p, &stats, &sens);
    for (i, (o, s)) in p.outputs.iter().zip(&stats).enumerate() {
        output_charts(&mut out, i, o, s, &sens[i]);
    }
    let v = &sim.outputs[0];
    out.charts.push(convergence(main, v));
    if let Some(c) = &p.correlations {
        if c.names.len() > 1 {
            out.charts.push(correlation_chart(&sim, &input_names, c));
        }
    }
    let mut inputs = ResultTable::new(
        "inputs",
        "Entradas simuladas",
        &[("Entrada", Nf::Auto), ("Distribución", Nf::Auto), ("Media teórica", Nf::Auto), ("Media simulada", Nf::Auto), ("P10", Nf::Auto), ("P50", Nf::Auto), ("P90", Nf::Auto)],
    )
    .section(Section::Diagnostics);
    let mut percentiles = serde_json::Map::new();
    for (i, x) in p.inputs.iter().zip(&sim.inputs) {
        let mut v = x.clone();
        v.par_sort_unstable_by(f64::total_cmp);
        let q = [0.1, 0.5, 0.9].map(|p| quantile_sorted(&v, p));
        inputs.push(vec![i.name.as_str().into(), i.distribution.label().into(), i.distribution.mean().into(), mean(&v).into(), q[0].into(), q[1].into(), q[2].into()]);
        percentiles.insert(i.name.clone(), json!({ "p10": q[0], "p50": q[1], "p90": q[2] }));
    }
    out.tables.push(inputs);
    out.charts.push(
        Chart::new("graph", "Grafo de dependencias", ChartData::Graph { nodes: model.nodes.clone(), edges: model.edges.clone() }).section(Section::Diagnostics),
    );

    out.assumptions = checks(p, &sim, &stats);
    interpret(&mut out, p, &stats, &sens);
    let curves: Vec<_> = p
        .outputs
        .iter()
        .zip(&stats)
        .map(|(o, s)| {
            let q = [0.1, 0.5, 0.9].map(|p| quantile_sorted(&s.sorted, p));
            percentiles.insert(o.name.clone(), json!({ "p10": q[0], "p50": q[1], "p90": q[2] }));
            json!({
                "name": o.name,
                "label": o.title(),
                "threshold": o.threshold,
                "goal": o.goal,
                "undefined": s.undefined as f64 / p.iterations as f64,
                // Quantiles at 0, 0.5%, …, 100% to evaluate any threshold.
                "quantiles": (0..=200).map(|i| quantile_sorted(&s.sorted, f64::from(i) / 200.0)).collect::<Vec<_>>(),
            })
        })
        .collect();
    out.payload = json!({ "outputs": curves, "percentiles": percentiles, "iterations": p.iterations });
    Ok(out)
}

/// Tail values are reported as losses: positive means losing.
fn loss(v: f64, goal: Goal) -> f64 {
    if goal == Goal::Higher {
        -v
    } else {
        v
    }
}

fn summary_tables(out: &mut AnalysisResult, p: &RiskParams, stats: &[OutputStats], sens: &[Vec<Driver>]) {
    let mut t = ResultTable::new(
        "outputs",
        "Resultados simulados",
        &[
            ("Salida", Nf::Auto), ("Media", Nf::Auto), ("Desv. típica", Nf::Auto), ("Mín.", Nf::Auto), ("P5", Nf::Auto), ("P10", Nf::Auto), ("P25", Nf::Auto),
            ("P50", Nf::Auto), ("P75", Nf::Auto), ("P90", Nf::Auto), ("P95", Nf::Auto), ("Máx.", Nf::Auto), ("Umbral", Nf::Auto), ("Prob. favorable", Nf::Percent), ("Sin definir", Nf::Percent),
        ],
    );
    let mut r = ResultTable::new(
        "tail",
        "Riesgo de cola",
        &[("Salida", Nf::Auto), ("Nivel", Nf::Percent), ("Valor en la cola", Nf::Auto), ("Media en la cola", Nf::Auto), ("VaR", Nf::Auto), ("CVaR", Nf::Auto)],
    );
    for (o, s) in p.outputs.iter().zip(stats) {
        let q = |p| Cell::from(quantile_sorted(&s.sorted, p));
        t.push(vec![
            o.title().into(), s.mean.into(), s.std.into(), q(0.0), q(0.05), q(0.10), q(0.25), q(0.5), q(0.75), q(0.9), q(0.95), q(1.0),
            o.threshold.into(), s.favourable.into(), (s.undefined as f64 / p.iterations as f64).into(),
        ]);
        for (level, (v, c)) in [0.95, 0.99].into_iter().zip(s.tail) {
            r.push(vec![o.title().into(), level.into(), v.into(), c.into(), loss(v, o.goal).into(), loss(c, o.goal).into()]);
        }
    }
    out.tables.extend([t, r]);
    let mut d = ResultTable::new(
        "drivers",
        "Sensibilidad a las entradas",
        &[("Salida", Nf::Auto), ("Entrada", Nf::Auto), ("Spearman", Nf::Auto), ("Contribución a la varianza", Nf::Percent), ("Media con entrada baja (10 %)", Nf::Auto), ("Media con entrada alta (10 %)", Nf::Auto)],
    );
    for (o, s) in p.outputs.iter().zip(sens) {
        for x in s.iter().take(12) {
            d.push(vec![o.title().into(), x.name.as_str().into(), x.rho.into(), x.share.into(), x.low.into(), x.high.into()]);
        }
    }
    out.tables.push(d);
}

fn output_charts(out: &mut AnalysisResult, i: usize, o: &RiskOutput, s: &OutputStats, sens: &[Driver]) {
    let title = o.title();
    // Extreme tails would flatten the histogram, so it covers 99.8% of cases.
    let (lo, hi) = (quantile_sorted(&s.sorted, 0.001), quantile_sorted(&s.sorted, 0.999));
    let body: Vec<f64> = s.sorted.iter().copied().filter(|v| *v >= lo && *v <= hi).collect();
    let (edges, counts) = histogram(&body, Some(60));
    let n = s.sorted.len() as f64;
    let mut markers = vec![Marker::x(quantile_sorted(&s.sorted, 0.05), "P5"), Marker::x(quantile_sorted(&s.sorted, 0.5), "P50"), Marker::x(quantile_sorted(&s.sorted, 0.95), "P95")];
    if let Some(t) = o.threshold {
        markers.push(Marker::x(t, "Umbral"));
    }
    let (cx, cy): (Vec<f64>, Vec<f64>) = (0..=400).map(|i| f64::from(i) / 400.0).map(|p| (quantile_sorted(&s.sorted, p), p)).filter(|(x, _)| *x >= lo && *x <= hi).unzip();
    out.charts.push(
        Chart::new(
            &format!("hist_{i}"),
            format!("Distribución y probabilidad acumulada · {title}"),
            ChartData::Histogram { edges, counts: counts.iter().map(|c| c / n).collect(), lines: vec![LineSeries::new("Acumulada", &cx, &cy).secondary()], markers },
        )
        .labels(title, "Frecuencia relativa"),
    );
    let top: Vec<&Driver> = sens.iter().take(10).collect();
    let names: Vec<String> = top.iter().map(|d| d.name.clone()).collect();
    let bar = |id: &str, chart: String, label: &str, values: Vec<f64>| {
        Chart::new(
            &format!("{id}_{i}"),
            chart,
            ChartData::Bar { categories: names.clone(), series: vec![BarSeries { name: label.into(), values }], horizontal: true, stacked: false, markers: vec![], lines: vec![] },
        )
        .labels(label, "")
    };
    out.charts.push(bar("tornado", format!("Tornado · {title}"), "Correlación de Spearman", top.iter().map(|d| d.rho).collect()));
    out.charts.push(bar("variance", format!("Contribución a la varianza · {title}"), "Contribución", top.iter().map(|d| d.share * d.rho.signum()).collect()).section(Section::Diagnostics));
}

/// Running mean with its 95% confidence band.
fn convergence(o: &RiskOutput, v: &[f64]) -> Chart {
    let step = (v.len() / 200).max(1);
    let (mut n, mut m, mut m2) = (0.0, 0.0, 0.0);
    let (mut x, mut y, mut lo, mut hi) = (vec![], vec![], vec![], vec![]);
    for (i, val) in v.iter().enumerate() {
        if val.is_finite() {
            n += 1.0;
            let d = val - m;
            m += d / n;
            m2 += d * (val - m);
        }
        if (i + 1) % step == 0 && n > 20.0 {
            let half = 1.96 * (m2 / (n - 1.0) / n).sqrt();
            x.push((i + 1) as f64);
            y.push(m);
            lo.push(m - half);
            hi.push(m + half);
        }
    }
    Chart::new(
        "convergence",
        format!("Convergencia de la media · {}", o.title()),
        ChartData::Line { series: vec![LineSeries::new("Media acumulada", &x, &y)], bands: vec![Band::new("IC 95 %", &x, &lo, &hi)], points: vec![], markers: vec![], x_axis: Default::default() },
    )
    .labels("Iteraciones", o.title())
    .section(Section::Validation)
}

fn correlation_chart(sim: &Simulation, names: &[&str], c: &Correlations) -> Chart {
    let idx: Vec<usize> = c.names.iter().filter_map(|n| names.iter().position(|m| m == n)).collect();
    let values = idx.iter().map(|i| idx.iter().map(|j| if i == j { 1.0 } else { spearman(&sim.inputs[*i], &sim.inputs[*j]) }).collect()).collect();
    Chart::new("input_correlation", "Correlación obtenida entre entradas", ChartData::Heatmap { x: c.names.clone(), y: c.names.clone(), values, min: -1.0, max: 1.0 }).section(Section::Diagnostics)
}

fn checks(p: &RiskParams, sim: &Simulation, stats: &[OutputStats]) -> Vec<AssumptionCheck> {
    let mut out = Vec::new();
    let s = &stats[0];
    let error = s.std / (s.sorted.len() as f64).sqrt();
    let relative = error / s.std.max(s.mean.abs()).max(f64::MIN_POSITIVE);
    out.push(check(
        "convergence",
        "Convergencia",
        if relative <= 0.015 { Status::Ok } else { Status::Warn },
        Some(error),
        format!(
            "Con {} iteraciones, el error de muestreo de la media es como mucho {}{}.",
            num(p.iterations as f64, 0),
            auto(error),
            if relative <= 0.015 { "" } else { "; aumenta las iteraciones para afinar las colas" }
        ),
    ));
    let tail = (0.01 * s.sorted.len() as f64) as usize;
    out.push(check(
        "tail",
        "Escenarios en la cola del 1 %",
        if tail >= 100 { Status::Ok } else { Status::Warn },
        Some(tail as f64),
        format!("El CVaR del 99 % se apoya en {tail} escenarios{}.", if tail >= 100 { "" } else { "; con al menos 10.000 iteraciones sería más estable" }),
    ));
    for (o, s) in p.outputs.iter().zip(stats).filter(|(_, s)| s.undefined > 0) {
        let share = s.undefined as f64 / p.iterations as f64;
        out.push(check(
            &format!("undefined_{}", o.name),
            &format!("Escenarios sin valor · {}", o.title()),
            if share < 0.05 { Status::Warn } else { Status::Violated },
            Some(share),
            format!(
                "«{}» no existe en el {} de los escenarios (por ejemplo, una inversión que no se recupera o una TIR sin solución). Las estadísticas usan solo el resto; la probabilidad favorable los cuenta como desfavorables.",
                o.title(),
                pct(share, 1)
            ),
        ));
    }
    let correlated = p.correlations.as_ref().is_some_and(|c| c.names.len() > 1);
    if sim.repaired {
        out.push(check("correlation", "Matriz de correlaciones", Status::Warn, None, "Las correlaciones indicadas eran incompatibles entre sí y se han sustituido por la matriz válida más próxima. Revisa la correlación obtenida.".into()));
    } else if !correlated && p.inputs.len() > 1 {
        out.push(check("correlation", "Independencia entre entradas", Status::Warn, None, "Las entradas se simulan como independientes. Si algunas se mueven juntas (precio y coste, por ejemplo), añade correlaciones: el riesgo total puede cambiar.".into()));
    } else if correlated {
        out.push(check("correlation", "Matriz de correlaciones", Status::Ok, None, "Las correlaciones son coherentes y se han aplicado con el método de Iman-Conover.".into()));
    }
    out
}

fn interpret(out: &mut AnalysisResult, p: &RiskParams, stats: &[OutputStats], sens: &[Vec<Driver>]) {
    for (i, (o, s)) in p.outputs.iter().zip(stats).enumerate() {
        let title = o.title();
        if i < 4 {
            out.interpretation.push(format!(
                "{title}: media {}, con un 90 % de los escenarios entre {} y {}.",
                auto(s.mean),
                auto(quantile_sorted(&s.sorted, 0.05)),
                auto(quantile_sorted(&s.sorted, 0.95))
            ));
        }
        if let (Some(t), Some(f)) = (o.threshold, s.favourable) {
            out.interpretation.push(format!(
                "La probabilidad de que {title} {} {} es del {}.",
                if o.goal == Goal::Higher { "supere" } else { "no pase de" },
                auto(t),
                pct(f, 1)
            ));
        }
    }
    let (o, s) = (&p.outputs[0], &stats[0]);
    out.interpretation.push(format!(
        "En el 5 % de escenarios más desfavorables, {} vale de media {} (en el 1 %, {}).",
        o.title(),
        auto(s.tail[0].1),
        auto(s.tail[1].1)
    ));
    let main: Vec<String> = sens[0].iter().take(3).filter(|d| d.share > 0.02).map(|d| format!("{} ({})", d.name, pct(d.share, 0))).collect();
    if !main.is_empty() {
        out.interpretation.push(format!("La incertidumbre de {} procede sobre todo de {}.", o.title(), main.join(", ")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::InputDistribution;
    use crate::template::industrial_dcf;
    use stataxis_stats::dist::{norm_pdf, norm_quantile};

    #[test]
    fn stops_in_every_phase() {
        let mut p = industrial_dcf();
        p.iterations = 20_000;
        for phase in ["Generando muestras", "Simulando escenarios", "Resumiendo resultados"] {
            let ctx = RunContext::new(1);
            let cancel = ctx.cancel.clone();
            let ctx = ctx.with_progress(std::sync::Arc::new(move |_, message: &str| {
                if message == phase {
                    cancel.cancel();
                }
            }));
            assert_eq!(monte_carlo(&p, &ctx).unwrap_err(), StatError::Cancelled, "{phase}");
        }
    }

    #[test]
    fn risk_metrics_of_a_normal_output() {
        let p = RiskParams {
            inputs: vec![
                RiskInput { name: "a".into(), distribution: InputDistribution::Normal { mean: 100.0, std: 30.0 } },
                RiskInput { name: "b".into(), distribution: InputDistribution::Normal { mean: 0.0, std: 40.0 } },
            ],
            equations: vec![Equation { name: "s".into(), expression: "a - b".into() }],
            outputs: vec![RiskOutput { name: "s".into(), label: None, threshold: Some(0.0), goal: Goal::Higher }],
            correlations: None,
            iterations: 200_000,
            sampling: SamplingMethod::LatinHypercube,
        };
        let r = monte_carlo(&p, &RunContext::new(11)).unwrap();
        let close = |k: &str, v: f64, tol: f64| assert!((r.metric(k).unwrap() - v).abs() < tol, "{k}: {:?} vs {v}", r.metric(k));
        // Exact values for a normal with mean 100 and deviation 50.
        close("mean", 100.0, 0.02);
        close("p5", 100.0 + 50.0 * norm_quantile(0.05), 0.5);
        close("p_threshold", 0.97725, 1e-3);
        close("var95", -(100.0 - 50.0 * 1.644854), 0.5);
        close("cvar95", -(100.0 - 50.0 * norm_pdf(1.644854) / 0.05), 0.6);
        close("cvar99", -(100.0 - 50.0 * norm_pdf(2.326348) / 0.01), 1.2);
        let d = r.tables.iter().find(|t| t.id == "drivers").unwrap();
        // Contribution to variance: 40² / (30² + 40²) = 64%.
        assert_eq!(d.rows[0][1], Cell::from("b"));
        assert!((d.rows[0][3].as_f64().unwrap() - 0.64).abs() < 0.01 && d.rows[0][2].as_f64().unwrap() < 0.0);
    }

    #[test]
    fn industrial_project_template() {
        let mut p = industrial_dcf();
        p.iterations = 5_000;
        let r = monte_carlo(&p, &RunContext::default()).unwrap();
        let prob = r.metric("p_threshold").unwrap();
        assert!((0.5..0.99).contains(&prob), "{prob}");
        // NPV above zero is equivalent to IRR above the discount rate.
        let m = compile(&p.inputs, &p.equations, &["van".into()]).unwrap();
        let env = m.evaluate(&p.inputs.iter().map(|i| i.distribution.mean()).collect::<Vec<_>>());
        let get = |n: &str| env[m.names.iter().position(|x| x == n).unwrap()];
        assert_eq!(get("van") > 0.0, get("tir") > get("coste_capital"));
        assert_eq!(r.payload["outputs"].as_array().unwrap().len(), 6);
        assert!(r.payload["percentiles"]["volumen"]["p90"].as_f64().unwrap() > 10_000.0);
        assert!(serde_json::to_string(&r).unwrap().len() < 400_000);
    }

    #[test]
    fn lower_is_better_uses_the_upper_tail() {
        let v: Vec<f64> = (1..=100).map(f64::from).collect();
        let (q, m) = tail(&v, 0.95, Goal::Lower);
        assert!((q - 95.05).abs() < 1e-9 && (m - 98.0).abs() < 1e-9);
        let o = RiskOutput { name: "x".into(), label: None, threshold: Some(50.0), goal: Goal::Lower };
        let mut with_gaps = v.clone();
        with_gaps.extend([f64::NAN; 100]);
        let s = output_stats(&with_gaps, &o).unwrap();
        assert_eq!((s.favourable, s.undefined), (Some(0.25), 100));
        assert!(output_stats(&[f64::NAN; 100], &o).is_err());
    }

    #[test]
    fn rejects_bad_requests() {
        let mut p = industrial_dcf();
        p.iterations = 10;
        assert!(monte_carlo(&p, &RunContext::default()).is_err());
        p.iterations = 1_000;
        p.outputs.clear();
        assert!(monte_carlo(&p, &RunContext::default()).is_err());
        assert!(function_signatures().iter().any(|s| s.starts_with("xirr")));
    }
}
