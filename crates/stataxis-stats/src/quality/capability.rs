//! Capability of a process against its specification limits.

use super::control::{control, note, ControlParams, Kind, Rules};
use super::{subgroups, within, Within};
use crate::analysis::{fitted_histogram, probability_paper};
use crate::descriptive::{mean, std_dev};
use crate::dist::{chi2_quantile, norm_cdf, norm_quantile};
use crate::fit::{evaluate, fit_family, Distribution, Family};
use crate::normality::recommended;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::format::{num, p_value, pct, trimmed};
use stataxis_core::{t, tf, AnalysisResult, Cell, ChartData, Marker, Metric, Module, NumberFormat as Nf, Result, ResultTable, StatError, Status, Table};

fn default_size() -> usize {
    5
}
fn default_confidence() -> f64 {
    0.95
}
fn default_goal() -> f64 {
    1.33
}
fn default_family() -> Family {
    Family::Normal
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CapabilityParams {
    /// Medidas. Con varias columnas, cada fila es un subgrupo.
    pub columns: Vec<String>,
    /// Columna que identifica el subgrupo.
    #[serde(default)]
    pub subgroup: Option<String>,
    /// Medidas consecutivas de cada subgrupo cuando no hay columna que lo identifique.
    #[serde(default = "default_size")]
    pub size: usize,
    /// Límite inferior de especificación.
    #[serde(default)]
    pub lower: Option<f64>,
    /// Límite superior de especificación.
    #[serde(default)]
    pub upper: Option<f64>,
    /// Valor nominal, para calcular Cpm.
    #[serde(default)]
    pub target: Option<f64>,
    /// Estimación de la desviación típica a corto plazo.
    #[serde(default)]
    pub within: Within,
    /// Distribución de las medidas; con una distinta de la normal se usan sus percentiles.
    #[serde(default = "default_family")]
    pub family: Family,
    /// Valor mínimo exigido a Cpk.
    #[serde(default = "default_goal")]
    pub goal: f64,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
}

/// Two-sided, lower and upper indexes and the worst of the last two.
#[derive(Debug, Clone, Copy)]
pub struct Indexes {
    pub two: Option<f64>,
    pub low: Option<f64>,
    pub high: Option<f64>,
}

impl Indexes {
    /// `spread` is what lies between the centre and each natural limit.
    fn new(center: f64, spread: (f64, f64), lower: Option<f64>, upper: Option<f64>) -> Self {
        Self {
            two: lower.zip(upper).map(|(l, u)| (u - l) / (spread.0 + spread.1)),
            low: lower.map(|l| (center - l) / spread.0),
            high: upper.map(|u| (u - center) / spread.1),
        }
    }

    pub fn worst(&self) -> f64 {
        self.low.unwrap_or(f64::INFINITY).min(self.high.unwrap_or(f64::INFINITY))
    }
}

pub fn capability(table: &Table, p: &CapabilityParams) -> Result<AnalysisResult> {
    match (p.lower, p.upper) {
        (None, None) => return Err(StatError::invalid(t!("Indica al menos un límite de especificación."))),
        (Some(l), Some(u)) if l >= u => return Err(StatError::invalid(t!("El límite inferior de especificación debe ser menor que el superior."))),
        _ => {}
    }
    if !(p.confidence > 0.5 && p.confidence < 1.0) {
        return Err(StatError::invalid(t!("El nivel de confianza debe estar entre 50 % y 100 %.")));
    }
    let groups = subgroups(table, &p.columns, p.subgroup.as_ref(), p.size)?;
    let v: Vec<f64> = groups.iter().flat_map(|g| g.values.iter().copied()).collect();
    let name = p.columns.join(", ");
    if v.len() < 5 {
        return Err(StatError::insufficient(&name, 5, v.len()));
    }
    let n = v.len() as f64;
    let (m, s) = (mean(&v), std_dev(&v));
    if !(s > 0.0) {
        return Err(StatError::invalid(tf!("«{}» es constante.", name)));
    }
    let normal = p.family == Family::Normal;
    let overall_dist = if normal { Distribution::Normal { mean: m, std: s } } else { fit_family(&v, p.family)? };
    let (center, spread) = if normal {
        (m, (3.0 * s, 3.0 * s))
    } else {
        let q = |z: f64| overall_dist.quantile(norm_cdf(z));
        (q(0.0), (q(0.0) - q(-3.0), q(3.0) - q(0.0)))
    };
    let long = Indexes::new(center, spread, p.lower, p.upper);
    let short = if normal { Some(within(&groups, p.within)?) } else { None };
    let inside = short.map(|(sw, _)| Indexes::new(m, (3.0 * sw, 3.0 * sw), p.lower, p.upper));

    let z = norm_quantile(0.5 + p.confidence / 2.0);
    let a = 1.0 - p.confidence;
    let ci_two = |x: f64, df: f64| (x * (chi2_quantile(a / 2.0, df) / df).sqrt(), x * (chi2_quantile(1.0 - a / 2.0, df) / df).sqrt());
    let ci_one = |x: f64, df: f64| {
        let h = z * (1.0 / (9.0 * n) + x * x / (2.0 * df)).sqrt();
        (x - h, x + h)
    };
    let low_label = tf!("Inferior {}", pct(p.confidence, 0));
    let high_label = tf!("Superior {}", pct(p.confidence, 0));
    let mut idx = ResultTable::new("indexes", t!("Índices de capacidad"), &[(t!("Índice"), Nf::Auto), (t!("Valor"), Nf::Auto), (low_label.as_str(), Nf::Auto), (high_label.as_str(), Nf::Auto), (t!("Qué mide"), Nf::Auto)]);
    let mut row = |key: &str, v: Option<f64>, ci: Option<(f64, f64)>, what: &str| {
        if let Some(v) = v {
            idx.push(vec![key.into(), v.into(), ci.map(|c| c.0).into(), ci.map(|c| c.1).into(), what.into()]);
        }
    };
    if let (Some(i), Some((_, df))) = (inside, short) {
        row("Cp", i.two, i.two.map(|x| ci_two(x, df)), t!("Capacidad a corto plazo si estuviera centrado"));
        row("Cpk", Some(i.worst()), Some(ci_one(i.worst(), df)), t!("Capacidad a corto plazo con su centro real"));
        row("Cpl", i.low, i.low.map(|x| ci_one(x, df)), t!("Margen con el límite inferior"));
        row("Cpu", i.high, i.high.map(|x| ci_one(x, df)), t!("Margen con el límite superior"));
    }
    let df = n - 1.0;
    let ci = |x: Option<f64>, two: bool| x.filter(|_| normal).map(|x| if two { ci_two(x, df) } else { ci_one(x, df) });
    row("Pp", long.two, ci(long.two, true), t!("Capacidad a largo plazo si estuviera centrado"));
    row("Ppk", Some(long.worst()), ci(Some(long.worst()), false), t!("Capacidad a largo plazo con su centro real"));
    row("Ppl", long.low, ci(long.low, false), t!("Margen con el límite inferior"));
    row("Ppu", long.high, ci(long.high, false), t!("Margen con el límite superior"));
    if let (Some(target), Some(l), Some(u)) = (p.target, p.lower, p.upper) {
        let tau = (v.iter().map(|x| (x - target).powi(2)).sum::<f64>() / n).sqrt();
        row("Cpm", Some((u - l) / (6.0 * tau)), None, t!("Capacidad que penaliza alejarse del nominal"));
    }

    // Defects per million: observed, short term and long term.
    let observed = (v.iter().filter(|x| p.lower.is_some_and(|l| **x < l)).count() as f64 / n * 1e6, v.iter().filter(|x| p.upper.is_some_and(|u| **x > u)).count() as f64 / n * 1e6);
    let expected = |d: &Distribution| (p.lower.map_or(0.0, |l| d.cdf(l) * 1e6), p.upper.map_or(0.0, |u| match d {
        Distribution::Normal { mean, std } => norm_cdf((mean - u) / std) * 1e6,
        _ => (1.0 - d.cdf(u)) * 1e6,
    }));
    let long_ppm = expected(&overall_dist);
    let short_ppm = short.map(|(sw, _)| expected(&Distribution::Normal { mean: m, std: sw }));
    let mut ppm = ResultTable::new("ppm", t!("Partes por millón fuera de especificación"), &[(t!("Origen"), Nf::Auto), (t!("Por debajo"), Nf::Auto), (t!("Por encima"), Nf::Auto), (t!("Total"), Nf::Auto), (t!("Nivel sigma"), Nf::Auto)]);
    let mut add = |label: &str, x: (f64, f64)| {
        let total = x.0 + x.1;
        let level = if total > 0.0 && total < 1e6 { Cell::from(-norm_quantile(total / 1e6)) } else { Cell::Null };
        ppm.push(vec![label.into(), x.0.into(), x.1.into(), total.into(), level]);
    };
    add(t!("Observado"), observed);
    if let Some(x) = short_ppm {
        add(t!("Esperado a corto plazo"), x);
    }
    add(t!("Esperado a largo plazo"), long_ppm);

    let mut out = AnalysisResult::new(Module::Stats, tf!("Capacidad del proceso · {}", name));
    out.subtitle = match (p.lower, p.upper) {
        (Some(l), Some(u)) => tf!("Especificación de {} a {}", trimmed(l), trimmed(u)),
        (Some(l), None) => tf!("Especificación: al menos {}", trimmed(l)),
        (_, u) => tf!("Especificación: como mucho {}", trimmed(u.unwrap_or(f64::NAN))),
    };
    let tone = |x: f64| if x >= p.goal { Status::Ok } else if x >= 1.0 { Status::Warn } else { Status::Violated };
    if let Some(i) = inside {
        if let Some(cp) = i.two {
            out.metrics.push(Metric::new("cp", "Cp", cp).format(Nf::Auto));
        }
        out.metrics.push(Metric::new("cpk", "Cpk", i.worst()).format(Nf::Auto).tone(tone(i.worst())));
    }
    if let Some(pp) = long.two {
        out.metrics.push(Metric::new("pp", "Pp", pp).format(Nf::Auto));
    }
    out.metrics.push(Metric::new("ppk", "Ppk", long.worst()).format(Nf::Auto).tone(tone(long.worst())));
    out.metrics.push(Metric::new("ppm", t!("PPM a largo plazo"), long_ppm.0 + long_ppm.1).format(Nf::Auto));
    if let Some((sw, _)) = short {
        out.metrics.push(Metric::new("sigma_within", t!("Desv. típica a corto plazo"), sw));
    }
    out.metrics.push(Metric::new("sigma_overall", t!("Desv. típica a largo plazo"), s));
    out.metrics.push(Metric::new("n", t!("Observaciones"), v.len()).format(Nf::Integer));

    let (key, value) = inside.map_or(("Ppk", long.worst()), |i| ("Cpk", i.worst()));
    out.interpretation.push(if value >= p.goal {
        tf!("El proceso es capaz: {} = {}, por encima del mínimo exigido de {}.", key, num(value, 2), num(p.goal, 2))
    } else if value >= 1.0 {
        tf!("El proceso cumple con poco margen: {} = {}, por debajo del mínimo exigido de {}.", key, num(value, 2), num(p.goal, 2))
    } else {
        tf!("El proceso no es capaz: {} = {}. Se esperan {} piezas por millón fuera de especificación a largo plazo.", key, num(value, 2), num(long_ppm.0 + long_ppm.1, 0))
    });
    if let Some(i) = inside {
        if let Some(cp) = i.two.filter(|cp| *cp >= p.goal && i.worst() < p.goal) {
            out.interpretation.push(tf!("Con el proceso centrado se llegaría a {}: basta con mover la media hacia el centro de la especificación.", num(cp, 2)));
        }
        if long.worst() < 0.85 * i.worst() {
            out.interpretation.push(t!("La capacidad a largo plazo es bastante menor que a corto plazo: la media se desplaza entre subgrupos.").into());
        }
    }

    let fits = {
        let mut f = vec![(t!("Largo plazo"), Some(overall_dist))];
        if let Some((sw, _)) = short {
            f.push((t!("Corto plazo"), Some(Distribution::Normal { mean: m, std: sw })));
        }
        f
    };
    let mut chart = fitted_histogram("histogram", t!("Medidas y especificación"), &v, None, &fits, &name);
    if let ChartData::Histogram { markers, edges, counts, .. } = &mut chart.data {
        // Empty bars up to the limits, which would fall outside otherwise.
        let h = edges[1] - edges[0];
        let missing = |d: f64| ((d / h).ceil() + 1.0).clamp(0.0, 200.0) as usize;
        for _ in 0..p.lower.map_or(0, |l| missing(edges[0] - l)) {
            edges.insert(0, edges[0] - h);
            counts.insert(0, 0.0);
        }
        for _ in 0..p.upper.map_or(0, |u| missing(u - edges[edges.len() - 1])) {
            edges.push(edges[edges.len() - 1] + h);
            counts.push(0.0);
        }
        for (x, label) in [(p.lower, t!("LIE")), (p.target, t!("Nominal")), (p.upper, t!("LSE"))] {
            if let Some(x) = x {
                markers.push(Marker::x(x, label));
            }
        }
    }
    out.charts.push(chart);
    if normal {
        let rows: Vec<(f64, String)> = groups.iter().flat_map(|g| g.values.iter().map(|v| (*v, g.label.clone()))).collect();
        out.charts.push(probability_paper("qq", t!("Papel probabilístico normal"), &name, &rows).0);
    }

    // Capability means nothing for a process that is out of control.
    let single = groups.iter().all(|g| g.values.len() == 1);
    let largest = groups.iter().map(|g| g.values.len()).max().unwrap_or(1);
    let kind = if single { Kind::IMr } else if largest > 10 { Kind::XbarS } else { Kind::XbarR };
    let params = ControlParams { chart: kind, columns: p.columns.clone(), counts: None, subgroup: p.subgroup.clone(), size: p.size, inspected: None, inspected_size: None, rules: Rules::Limits, width: 3.0, center: None, sigma: None, lambda: 0.2, slack: 0.5, decision: 5.0, alpha: 0.0027 };
    if let Ok(c) = control(table, &params) {
        let signals = c.metric("signals").unwrap_or(0.0);
        let mut check = note("control", t!("Proceso bajo control"), if signals == 0.0 { Status::Ok } else { Status::Violated }, if signals == 0.0 { t!("Ningún punto sale de los límites de control.").into() } else { tf!("Puntos fuera de los límites de control: {}. La capacidad no es predecible hasta estabilizar el proceso.", num(signals, 0)) });
        if signals > 0.0 {
            check.action = Some(stataxis_core::QuickAction { label: t!("Abrir la carta de control").into(), kind: "quality.control".into(), params: serde_json::to_value(&params).unwrap_or_default(), filter: None });
        }
        out.assumptions.push(check);
        out.charts.extend(c.charts.into_iter().map(|c| c.section(stataxis_core::Section::Diagnostics)));
    }
    if normal {
        if let Ok((test, r)) = recommended(&v) {
            let ok = r.p_value >= 0.05;
            let mut c = note("normality", t!("Normalidad"), if ok { Status::Ok } else { Status::Warn }, tf!("{}: {}. {}", test, p_value(r.p_value), if ok { t!("Las medidas son compatibles con una normal.") } else { t!("Las medidas se apartan de la normal: elige otra distribución para calcular los índices con sus percentiles.") }));
            c.p_value = Some(r.p_value);
            out.assumptions.push(c);
        }
    } else {
        let f = evaluate(&v, overall_dist);
        let ok = f.ks_p_value >= 0.05;
        let mut c = note("fit", t!("Ajuste de la distribución"), if ok { Status::Ok } else { Status::Warn }, tf!("{}. Kolmogorov-Smirnov: {}.", overall_dist.describe(), p_value(f.ks_p_value)));
        c.p_value = Some(f.ks_p_value);
        out.assumptions.push(c);
        out.interpretation.push(t!("Con una distribución distinta de la normal los índices comparan la especificación con los percentiles 0,135 %, 50 % y 99,865 %, y solo describen el largo plazo.").into());
    }
    if n < 50.0 {
        out.assumptions.push(note("size", t!("Tamaño de muestra"), Status::Warn, tf!("Con {} medidas los índices son poco precisos: mira sus intervalos.", v.len())));
    }
    out.tables = vec![idx, ppm];
    Ok(out)
}
