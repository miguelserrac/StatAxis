//! Confidence intervals with their working shown, and the probability calculator.

use crate::analysis::Groups;
use crate::descriptive::{mean, std_dev};
use crate::dist::{chi2_quantile, t_quantile};
use crate::fit::Distribution;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::format::{auto, num, pct};
use stataxis_core::{
    t, tf, AnalysisResult, Chart, ChartData, LineSeries, Marker, Metric, Module, NumberFormat as Nf, Result, ResultTable, StatError, Table,
};

fn default_confidence() -> f64 {
    0.95
}

// ---------------------------------------------------------------- intervals

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct IntervalParams {
    /// Columna numérica.
    pub column: String,
    /// Columna de agrupación opcional.
    #[serde(default)]
    pub group: Option<String>,
    /// Nivel de confianza, entre 0,5 y 0,999.
    #[serde(default = "default_confidence")]
    pub confidence: f64,
}

/// Limits for the mean, the variance and the standard deviation of a normal sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Intervals {
    pub n: usize,
    pub df: f64,
    pub mean: f64,
    pub std: f64,
    pub t: f64,
    /// Quantiles of the chi-square, the upper one first.
    pub chi: (f64, f64),
    pub of_mean: (f64, f64),
    pub of_variance: (f64, f64),
}

pub fn intervals_of(v: &[f64], confidence: f64) -> Result<Intervals> {
    let n = v.len();
    if n < 2 {
        return Err(StatError::insufficient(t!("los intervalos de confianza"), 2, n));
    }
    let df = n as f64 - 1.0;
    let half = (1.0 - confidence) / 2.0;
    let (m, s) = (mean(v), std_dev(v));
    let q = t_quantile(1.0 - half, df);
    let chi = (chi2_quantile(1.0 - half, df), chi2_quantile(half, df));
    let e = q * s / (n as f64).sqrt();
    Ok(Intervals { n, df, mean: m, std: s, t: q, chi, of_mean: (m - e, m + e), of_variance: (df * s * s / chi.0, df * s * s / chi.1) })
}

pub fn intervals(table: &Table, p: &IntervalParams) -> Result<AnalysisResult> {
    if !(0.5..=0.999).contains(&p.confidence) {
        return Err(StatError::invalid(t!("El nivel de confianza debe estar entre 50 % y 99,9 %.")));
    }
    let groups: Groups = crate::analysis::labelled_groups(table, &p.column, p.group.as_ref())?;
    let level = pct(p.confidence, if (p.confidence * 100.0).fract().abs() < 1e-9 { 0 } else { 1 });
    let mut out = AnalysisResult::new(Module::Stats, tf!("Intervalos de confianza · {}", p.column));
    out.subtitle = match &p.group {
        Some(g) => tf!("{} por {}", level, g),
        None => level.clone(),
    };
    let mut limits = ResultTable::new(
        "intervals",
        &tf!("Intervalos al {}", level),
        &[
            (t!("Grupo"), Nf::Auto),
            (t!("Parámetro"), Nf::Auto),
            ("n", Nf::Integer),
            (t!("gl = n - 1"), Nf::Integer),
            (t!("Estimación"), Nf::Auto),
            (t!("Límite inferior"), Nf::Auto),
            (t!("Límite superior"), Nf::Auto),
        ],
    );
    let mut working = ResultTable::new("working", t!("Fórmulas con los números sustituidos"), &[(t!("Grupo"), Nf::Auto), (t!("Parámetro"), Nf::Auto), (t!("Fórmula"), Nf::Auto), (t!("Cálculo"), Nf::Auto)]);
    let exact = |v: f64| num(v, (2..6).find(|d| (v * 10f64.powi(*d) - (v * 10f64.powi(*d)).round()).abs() < 1e-9).unwrap_or(6) as usize);
    let a2 = exact((1.0 - p.confidence) / 2.0);
    let b2 = exact((1.0 + p.confidence) / 2.0);
    let mut means = (vec![], vec![], vec![], vec![]);
    for (name, v) in &groups {
        let r = intervals_of(v, p.confidence)?;
        let var = r.std * r.std;
        let of_std = (r.of_variance.0.sqrt(), r.of_variance.1.sqrt());
        let label = if p.group.is_some() { name.as_str() } else { t!("Total") };
        let show = |(a, b): (f64, f64)| format!("[{}; {}]", auto(a), auto(b));
        for (parameter, estimate, l) in [(t!("Media"), r.mean, r.of_mean), (t!("Varianza"), var, r.of_variance), (t!("Desviación típica"), r.std, of_std)] {
            limits.push(vec![label.into(), parameter.into(), r.n.into(), r.df.into(), estimate.into(), l.0.into(), l.1.into()]);
        }
        let df = num(r.df, 0);
        let head = format!("{df} = {} - 1", r.n);
        working.push(vec![label.into(), t!("Media").into(), "x̄ ± t(α/2; n-1) · s/√n".into(), format!("{} ± t({a2}; {df}) · {}/√{} = {} ± {} · {} = {}", auto(r.mean), auto(r.std), r.n, auto(r.mean), num(r.t, 4), auto(r.std / (r.n as f64).sqrt()), show(r.of_mean)).into()]);
        working.push(vec![
            label.into(),
            t!("Varianza").into(),
            "[(n-1)·s²/χ²(1-α/2); (n-1)·s²/χ²(α/2)]".into(),
            format!("[{df}·{v}/χ²({b2}; {df}); {df}·{v}/χ²({a2}; {df})] = [{df}·{v}/{}; {df}·{v}/{}] = {}", auto(r.chi.0), auto(r.chi.1), show(r.of_variance), v = auto(var)).into(),
        ]);
        working.push(vec![label.into(), t!("Desviación típica").into(), "√s²".into(), format!("[√{}; √{}] = {}", auto(r.of_variance.0), auto(r.of_variance.1), show(of_std)).into()]);
        if out.metrics.is_empty() {
            out.metrics = vec![
                Metric::new("mean", t!("Media"), r.mean),
                Metric::new("mean_low", t!("Media, límite inferior"), r.of_mean.0),
                Metric::new("mean_high", t!("Media, límite superior"), r.of_mean.1),
                Metric::new("std", t!("Desviación típica"), r.std),
                Metric::new("std_low", t!("Desviación, límite inferior"), of_std.0),
                Metric::new("std_high", t!("Desviación, límite superior"), of_std.1),
                Metric::new("df", t!("Grados de libertad"), r.df).format(Nf::Integer),
            ];
            out.interpretation.push(tf!("Con una confianza del {}, la media de {} está entre {} y {}, y su desviación típica entre {} y {}. Grados de libertad: {}.", level, name, auto(r.of_mean.0), auto(r.of_mean.1), auto(of_std.0), auto(of_std.1), head));
            out.interpretation.push(t!("El intervalo de la media tolera desviaciones moderadas de la normalidad; los de la varianza y la desviación típica, no.").into());
        }
        means.0.push(if p.group.is_some() { name.clone() } else { p.column.clone() });
        means.1.push(r.mean);
        means.2.push(r.of_mean.0);
        means.3.push(r.of_mean.1);
    }
    out.tables = vec![limits, working];
    out.charts.push(
        Chart::new(
            "means",
            tf!("Medias e intervalos al {}", level),
            ChartData::Means { categories: means.0, series: vec![stataxis_core::MeanSeries { name: t!("Media").into(), mean: means.1, low: means.2, high: means.3 }], legend: String::new() },
        )
        .labels(p.group.as_deref().unwrap_or(""), &p.column),
    );
    Ok(out)
}

// ---------------------------------------------------------------- calculator

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DistributionParams {
    pub distribution: Distribution,
    /// Valores en los que se calculan la densidad y la probabilidad acumulada.
    #[serde(default)]
    pub values: Vec<f64>,
    /// Probabilidades acumuladas (entre 0 y 1) cuyo valor se busca.
    #[serde(default)]
    pub probabilities: Vec<f64>,
}

pub fn distribution(p: &DistributionParams) -> Result<AnalysisResult> {
    let d = p.distribution;
    d.validate()?;
    if p.values.len() + p.probabilities.len() > 200 {
        return Err(StatError::invalid(t!("La calculadora admite hasta 200 valores a la vez.")));
    }
    if p.values.iter().any(|v| !v.is_finite()) || p.probabilities.iter().any(|q| !(*q > 0.0 && *q < 1.0)) {
        return Err(StatError::invalid(t!("Escribe valores numéricos y probabilidades entre 0 y 1, sin incluirlos.")));
    }
    let mut out = AnalysisResult::new(Module::Stats, tf!("Calculadora · {}", d.family().label()));
    out.subtitle = d.describe();
    out.metrics = vec![Metric::new("mean", t!("Media"), d.mean()), Metric::new("median", t!("Mediana"), d.quantile(0.5))];
    let mut markers = Vec::new();
    if !p.values.is_empty() {
        let mut table = ResultTable::new(
            "values",
            t!("Densidad y probabilidad acumulada"),
            &[("x", Nf::Auto), (t!("Densidad"), Nf::Auto), ("P(X ≤ x)", Nf::Auto), ("P(X > x)", Nf::Auto)],
        );
        for x in &p.values {
            table.push(vec![(*x).into(), d.pdf(*x).into(), d.cdf(*x).into(), (1.0 - d.cdf(*x)).into()]);
            markers.push(Marker::x(*x, auto(*x)));
        }
        if let [x] = p.values[..] {
            out.metrics.push(Metric::new("pdf", t!("Densidad"), d.pdf(x)));
            out.metrics.push(Metric::new("cdf", "P(X ≤ x)", d.cdf(x)));
            out.metrics.push(Metric::new("sf", "P(X > x)", 1.0 - d.cdf(x)));
        }
        out.tables.push(table);
    }
    if !p.probabilities.is_empty() {
        let mut table = ResultTable::new("quantiles", t!("Valores para cada probabilidad"), &[("P(X ≤ x)", Nf::Auto), ("P(X > x)", Nf::Auto), ("x", Nf::Auto)]);
        for q in &p.probabilities {
            table.push(vec![(*q).into(), (1.0 - q).into(), d.quantile(*q).into()]);
            // The same point may have been asked for as a value and as a probability.
            let (x, label) = (d.quantile(*q), auto(d.quantile(*q)));
            if !markers.iter().any(|m: &Marker| m.label == label) {
                markers.push(Marker::x(x, label));
            }
        }
        if let [q] = p.probabilities[..] {
            out.metrics.push(Metric::new("quantile", "x", d.quantile(q)));
        }
        out.tables.push(table);
    }
    let (mut lo, mut hi) = (d.quantile(0.001), d.quantile(0.999));
    let core = d.quantile(0.99) - d.quantile(0.01);
    // Very long tails would flatten the drawing.
    lo = lo.max(d.quantile(0.01) - core);
    hi = hi.min(d.quantile(0.99) + core);
    for m in &markers {
        lo = lo.min(m.value);
        hi = hi.max(m.value);
    }
    let x: Vec<f64> = (0..=300).map(|i| lo + (hi - lo) * f64::from(i) / 300.0).collect();
    let line = |id: &str, title: &str, label: &str, f: &dyn Fn(f64) -> f64| {
        let y: Vec<f64> = x.iter().map(|x| Some(f(*x)).filter(|v| v.is_finite()).unwrap_or(f64::NAN)).collect();
        Chart::new(id, title, ChartData::Line { series: vec![LineSeries::new(d.family().label(), &x, &y)], bands: vec![], points: vec![], markers: markers.clone(), x_axis: Default::default() }).labels("x", label)
    };
    out.charts = vec![line("pdf", t!("Función de densidad"), t!("Densidad"), &|x| d.pdf(x)), line("cdf", t!("Función de distribución acumulada"), "P(X ≤ x)", &|x| d.cdf(x))];
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stataxis_core::{Cell, Column};

    #[test]
    fn intervals_match_reference() {
        // SciPy: t.interval and chi2.ppf over the same values.
        let v = [2.3, 1.9, 2.8, 3.1, 2.2, 2.7, 1.6, 2.5];
        let r = intervals_of(&v, 0.95).unwrap();
        for (a, b) in [(r.of_mean.0, 1.976869875), (r.of_mean.1, 2.798130125), (r.of_variance.0, 0.105462740), (r.of_variance.1, 0.999337712), (r.t, 2.364624252)] {
            assert!((a - b).abs() < 1e-8, "{a} vs {b}");
        }
        let t = Table::new(vec![Column::numeric("d", v.to_vec())]);
        let out = intervals(&t, &IntervalParams { column: "d".into(), group: None, confidence: 0.95 }).unwrap();
        let Cell::Text(work) = &out.tables[1].rows[0][3] else { panic!() };
        let work = stataxis_core::i18n::local(work);
        assert!(work.contains("t(0,025; 7)") && work.contains("/√8"), "{work}");
        assert!(intervals(&t, &IntervalParams { column: "d".into(), group: None, confidence: 1.0 }).is_err());
    }

    #[test]
    fn calculator_answers_several_questions_at_once() {
        // F tables: F(0.95; 3, 12) = 3.4903.
        let p = DistributionParams { distribution: Distribution::F { df1: 3.0, df2: 12.0 }, values: vec![2.5, 3.4903], probabilities: vec![0.95, 0.99] };
        let out = distribution(&p).unwrap();
        assert!((out.tables[1].rows[0][2].as_f64().unwrap() - 3.4903).abs() < 1e-4);
        assert!((out.tables[1].rows[1][2].as_f64().unwrap() - 5.9525).abs() < 1e-4);
        assert!((out.tables[0].rows[1][3].as_f64().unwrap() - 0.05).abs() < 1e-5);
        assert!(distribution(&DistributionParams { probabilities: vec![1.0], ..p }).is_err());
    }
}
