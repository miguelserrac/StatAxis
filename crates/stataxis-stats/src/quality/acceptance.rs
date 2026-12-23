//! Acceptance sampling plans by attributes and by variables.

use super::control::note;
use crate::dist::{norm_cdf, norm_quantile};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::format::{num, pct};
use stataxis_core::{t, tf, AnalysisResult, Cell, Chart, ChartData, LineSeries, Marker, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, StatError, Status};
use statrs::function::beta::beta_reg;
use statrs::function::gamma::ln_gamma;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Plan {
    /// Se cuentan las unidades defectuosas de la muestra.
    #[default]
    Attributes,
    /// Se mide una característica normal con un límite de especificación.
    Variables,
}

fn default_aql() -> f64 {
    0.01
}
fn default_ltpd() -> f64 {
    0.06
}
fn default_alpha() -> f64 {
    0.05
}
fn default_beta() -> f64 {
    0.10
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AcceptanceParams {
    #[serde(default)]
    pub plan: Plan,
    /// Nivel de calidad aceptable: proporción defectuosa que casi siempre se acepta.
    #[serde(default = "default_aql")]
    pub aql: f64,
    /// Proporción defectuosa que casi siempre se rechaza.
    #[serde(default = "default_ltpd")]
    pub ltpd: f64,
    /// Riesgo del productor.
    #[serde(default = "default_alpha")]
    pub alpha: f64,
    /// Riesgo del consumidor.
    #[serde(default = "default_beta")]
    pub beta: f64,
    /// Tamaño del lote; vacío si es muy grande.
    #[serde(default)]
    pub lot: Option<u64>,
    /// Tamaño de muestra de un plan ya definido; vacío para calcularlo.
    #[serde(default)]
    pub n: Option<u64>,
    /// Defectuosas admitidas en un plan por atributos ya definido.
    #[serde(default)]
    pub c: Option<u64>,
    /// Constante de aceptación de un plan por variables ya definido.
    #[serde(default)]
    pub k: Option<f64>,
    /// En el plan por variables, la desviación típica se conoce.
    #[serde(default)]
    pub known_sigma: bool,
}

/// Probability of at most `c` defectives in `n` units, taken from a lot or
/// from an endless process.
pub fn at_most(c: u64, n: u64, p: f64, lot: Option<u64>) -> f64 {
    if let Some(lot) = lot {
        let bad = (p * lot as f64).round() as u64;
        let choose = |a: u64, b: u64| ln_gamma(a as f64 + 1.0) - ln_gamma(b as f64 + 1.0) - ln_gamma((a - b) as f64 + 1.0);
        let all = choose(lot, n);
        return (n.saturating_sub(lot - bad)..=c.min(n).min(bad)).map(|x| (choose(bad, x) + choose(lot - bad, n - x) - all).exp()).sum::<f64>().min(1.0);
    }
    if c >= n || p <= 0.0 {
        1.0
    } else if p >= 1.0 {
        0.0
    } else {
        beta_reg((n - c) as f64, c as f64 + 1.0, 1.0 - p)
    }
}

/// Smallest plan by attributes that respects both risks.
pub fn design(p: &AcceptanceParams) -> Result<(u64, u64)> {
    let top = p.lot.unwrap_or(1_000_000);
    for c in 0..=2000u64 {
        // The chance of accepting a bad lot only falls with the size.
        let (mut lo, mut hi) = (c + 1, top);
        if lo > hi || at_most(c, hi, p.ltpd, p.lot) > p.beta {
            break;
        }
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if at_most(c, mid, p.ltpd, p.lot) <= p.beta { hi = mid } else { lo = mid + 1 }
        }
        if at_most(c, lo, p.aql, p.lot) >= 1.0 - p.alpha {
            return Ok((lo, c));
        }
    }
    Err(StatError::invalid(t!("Ningún plan cumple los dos riesgos con ese lote: separa más los dos niveles de calidad o admite más riesgo.")))
}

pub fn acceptance(p: &AcceptanceParams) -> Result<AnalysisResult> {
    if !(p.aql > 0.0 && p.aql < p.ltpd && p.ltpd < 1.0) {
        return Err(StatError::invalid(t!("El nivel aceptable debe ser mayor que 0 y menor que el rechazable, y este menor que 100 %.")));
    }
    if [p.alpha, p.beta].iter().any(|r| !(*r > 0.0 && *r < 0.5)) {
        return Err(StatError::invalid(t!("Los riesgos deben estar entre 0 y 50 %.")));
    }
    if p.lot.is_some_and(|l| !(2..=100_000_000).contains(&l)) {
        return Err(StatError::invalid(t!("El tamaño del lote debe ser al menos 2.")));
    }
    if let (Some(n), Some(l)) = (p.n, p.lot) {
        if n > l {
            return Err(StatError::invalid(t!("La muestra no puede ser mayor que el lote.")));
        }
    }
    if p.n == Some(0) {
        return Err(StatError::invalid(t!("La muestra necesita al menos una unidad.")));
    }
    let mut out = AnalysisResult::new(Module::Stats, "");
    let accept: Box<dyn Fn(f64) -> f64>;
    let n;
    if p.plan == Plan::Attributes {
        let c;
        (n, c) = match (p.n, p.c) {
            (Some(n), Some(c)) if c < n => (n, c),
            (Some(_), Some(_)) => return Err(StatError::invalid(t!("Las defectuosas admitidas deben ser menos que la muestra."))),
            (None, None) => design(p)?,
            _ => return Err(StatError::invalid(t!("Para evaluar un plan indica la muestra y las defectuosas admitidas; para calcularlo, deja las dos vacías."))),
        };
        let lot = p.lot;
        accept = Box::new(move |q| at_most(c, n, q, lot));
        out.title = t!("Plan de muestreo por atributos").into();
        out.metrics = vec![Metric::new("n", t!("Tamaño de muestra"), n as usize).format(Nf::Integer), Metric::new("c", t!("Defectuosas admitidas"), c as usize).format(Nf::Integer)];
        out.interpretation.push(tf!("Inspecciona {} unidades al azar y acepta el lote si hay {} defectuosas o menos.", n, c));
        out.assumptions.push(if lot.is_some() { note("model", t!("Modelo"), Status::Ok, t!("Probabilidades exactas de una muestra sin reposición (hipergeométrica).").into()) } else { note("model", t!("Modelo"), Status::Ok, t!("Lote grande frente a la muestra: probabilidades de la binomial.").into()) });
    } else {
        let (z1, z2, za, zb) = (norm_quantile(1.0 - p.aql), norm_quantile(1.0 - p.ltpd), norm_quantile(1.0 - p.alpha), norm_quantile(1.0 - p.beta));
        let extra = |k: f64| if p.known_sigma { 1.0 } else { 1.0 + k * k / 2.0 };
        let k;
        (n, k) = match (p.n, p.k) {
            (Some(n), Some(k)) if n > 1 || p.known_sigma => (n, k),
            (Some(_), Some(_)) => return Err(StatError::invalid(t!("Con la desviación típica desconocida hacen falta al menos dos medidas."))),
            (None, None) => {
                let k = (z2 * za + z1 * zb) / (za + zb);
                ((((za + zb) / (z1 - z2)).powi(2) * extra(k)).ceil() as u64, k)
            }
            _ => return Err(StatError::invalid(t!("Para evaluar un plan indica la muestra y la constante k; para calcularlo, deja las dos vacías."))),
        };
        if p.lot.is_some_and(|l| n > l) {
            return Err(StatError::invalid(t!("Ningún plan cumple los dos riesgos con ese lote: separa más los dos niveles de calidad o admite más riesgo.")));
        }
        let scale = (n as f64 / extra(k)).sqrt();
        accept = Box::new(move |q| if q <= 0.0 { 1.0 } else if q >= 1.0 { 0.0 } else { norm_cdf((norm_quantile(1.0 - q) - k) * scale) });
        out.title = t!("Plan de muestreo por variables").into();
        out.metrics = vec![Metric::new("n", t!("Tamaño de muestra"), n as usize).format(Nf::Integer), Metric::new("k", t!("Constante de aceptación k"), k).format(Nf::Auto)];
        out.interpretation.push(tf!("Mide {} unidades y acepta el lote si la distancia entre la media y el límite de especificación es de al menos {} desviaciones típicas.", n, num(k, 3)));
        out.assumptions.push(note("normality", t!("Normalidad"), Status::Warn, t!("El plan supone que la característica es normal; compruébalo con medidas anteriores. Vale para un solo límite de especificación.").into()));
        if !p.known_sigma {
            out.assumptions.push(note("model", t!("Modelo"), Status::Ok, t!("Desviación típica estimada con la muestra: aproximación normal habitual.").into()));
        }
    }
    let (good, bad) = (1.0 - accept(p.aql), accept(p.ltpd));
    let meets = good <= p.alpha + 1e-9 && bad <= p.beta + 1e-9;
    // Rounding the size up can move one of the risks a little.
    let near = p.plan == Plan::Variables && p.n.is_none();
    let ok = meets || near;
    out.metrics.push(Metric::new("producer", t!("Riesgo del productor"), good).format(Nf::Percent).tone(if ok || good <= p.alpha { Status::Ok } else { Status::Violated }));
    out.metrics.push(Metric::new("consumer", t!("Riesgo del consumidor"), bad).format(Nf::Percent).tone(if ok || bad <= p.beta { Status::Ok } else { Status::Violated }));
    out.interpretation.push(tf!("Un lote con un {} de defectuosas se rechaza el {} de las veces, y uno con un {} se acepta el {}.", pct(p.aql, 2), pct(good, 1), pct(p.ltpd, 2), pct(bad, 1)));
    if !ok {
        out.interpretation.push(tf!("El plan no respeta los riesgos pedidos ({} y {}).", pct(p.alpha, 1), pct(p.beta, 1)));
    }

    // Curves up to where almost every lot is rejected.
    let mut top = p.ltpd;
    while accept(top) > 0.005 && top < 1.0 {
        top = (top * 1.2).min(1.0);
    }
    let q: Vec<f64> = match p.lot {
        // Only whole numbers of defectives exist in a lot.
        Some(l) if p.plan == Plan::Attributes => {
            let last = (top * l as f64).ceil() as u64;
            let step = (last / 200).max(1);
            (0..=last / step).map(|i| (i * step) as f64 / l as f64).collect()
        }
        _ => (0..=200).map(|i| top * f64::from(i) / 200.0).collect(),
    };
    let pa: Vec<f64> = q.iter().map(|q| accept(*q)).collect();
    let nf = n as f64;
    let rest = p.lot.map_or(1.0, |l| (l as f64 - nf) / l as f64);
    let aoq: Vec<f64> = q.iter().zip(&pa).map(|(q, a)| q * a * rest).collect();
    let peak = (0..q.len()).max_by(|a, b| aoq[*a].total_cmp(&aoq[*b])).unwrap_or(0);
    let hundred = |v: &[f64]| v.iter().map(|x| 100.0 * x).collect::<Vec<_>>();
    let x = hundred(&q);
    let defective = t!("% defectuoso del lote");
    out.metrics.push(Metric::new("aoql", t!("Calidad media de salida límite"), aoq[peak]).format(Nf::Percent));
    out.interpretation.push(tf!("Si los lotes rechazados se inspeccionan enteros y se sustituyen las defectuosas, lo que sale no supera de media el {} de defectuosas.", pct(aoq[peak], 2)));
    out.charts.push(Chart::new("oc", t!("Curva característica de operación"), ChartData::Line {
        series: vec![LineSeries::new(t!("Probabilidad de aceptar"), &x, &hundred(&pa))],
        bands: vec![],
        points: vec![PointSet::new(t!("Niveles pedidos"), &[100.0 * p.aql, 100.0 * p.ltpd], &[100.0 * (1.0 - p.alpha), 100.0 * p.beta]).labelled(vec![t!("Aceptable").into(), t!("Rechazable").into()])],
        markers: vec![], x_axis: Default::default(),
    }).labels(defective, t!("% de lotes aceptados")));
    out.charts.push(Chart::new("aoq", t!("Calidad media de salida"), ChartData::Line { series: vec![LineSeries::new(t!("% defectuoso de salida"), &x, &hundred(&aoq))], bands: vec![], points: vec![], markers: vec![Marker::y(100.0 * aoq[peak], t!("Límite"))], x_axis: Default::default() }).labels(defective, t!("% defectuoso de salida")));
    if let Some(l) = p.lot {
        let ati: Vec<f64> = pa.iter().map(|a| nf + (1.0 - a) * (l as f64 - nf)).collect();
        out.charts.push(Chart::new("ati", t!("Inspección media por lote"), ChartData::Line { series: vec![LineSeries::new(t!("Unidades inspeccionadas"), &x, &ati)], bands: vec![], points: vec![], markers: vec![], x_axis: Default::default() }).labels(defective, t!("Unidades inspeccionadas")));
    }
    let mut points = ResultTable::new("curve", t!("Puntos de la curva"), &[(t!("Defectuoso en el lote"), Nf::Percent), (t!("Probabilidad de aceptar"), Nf::Percent), (t!("Calidad de salida"), Nf::Percent), (t!("Unidades inspeccionadas de media"), Nf::Auto)]);
    let mut at: Vec<f64> = vec![p.aql, p.ltpd];
    at.extend([0.5, 0.75, 1.5, 2.0, 3.0].iter().map(|f| f * p.aql));
    at.extend([0.5, 0.75, 1.25, 1.5].iter().map(|f| f * p.ltpd));
    at.retain(|q| *q < 1.0);
    at.sort_by(f64::total_cmp);
    at.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    for q in at {
        let a = accept(q);
        points.push(vec![q.into(), a.into(), (q * a * rest).into(), p.lot.map_or(Cell::Null, |l| (nf + (1.0 - a) * (l as f64 - nf)).into())]);
    }
    out.tables.push(points);
    out.subtitle = p.lot.map_or_else(|| t!("Lote grande").into(), |l| tf!("Lote de {} unidades", l));
    Ok(out)
}
