//! Curves of one variable: models that become a line, polynomials and any
//! equation written by the user.

use crate::analysis::{action, check, check_alpha, residual_charts, scatter};
use crate::anova::fit_summary;
use crate::effects::coefficient;
use crate::factorial::aic;
use faer::Mat;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use stataxis_core::expr::Expression;
use stataxis_core::format::{auto, num, p_value, pct};
use stataxis_core::{t, tf, AnalysisResult, AssumptionCheck, Band, Cell, Chart, LineSeries, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, RunContext, Section, StatError, Status, Table};
use stataxis_stats::descriptive::mean;
use stataxis_stats::dist::{f_sf, norm_cdf, norm_quantile, t_quantile, t_two_sided};
use stataxis_stats::linalg::{from_columns, inverse_spd, least_squares};
use stataxis_stats::normality::recommended;
use std::collections::{BTreeMap, BTreeSet};

fn default_alpha() -> f64 {
    0.05
}
fn default_degree() -> usize {
    2
}

/// Rows where both columns have a number.
fn pairs(t: &Table, x: &str, y: &str, least: usize) -> Result<(Vec<usize>, Vec<f64>, Vec<f64>)> {
    if x == y {
        return Err(StatError::invalid(t!("Elige dos columnas distintas.")));
    }
    let (a, b) = (t.numeric(x)?, t.numeric(y)?);
    let rows: Vec<usize> = (0..a.len()).filter(|i| a[*i].is_finite() && b[*i].is_finite()).collect();
    if rows.len() < least {
        return Err(StatError::insufficient(t!("el modelo"), least, rows.len()));
    }
    let (px, py): (Vec<f64>, Vec<f64>) = rows.iter().map(|i| (a[*i], b[*i])).unzip();
    if px.iter().all(|v| *v == px[0]) || py.iter().all(|v| *v == py[0]) {
        return Err(StatError::invalid(t!("Una de las dos columnas es constante.")));
    }
    Ok((rows, px, py))
}

fn grid(x: &[f64]) -> Vec<f64> {
    let (a, b) = x.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
    (0..=120).map(|i| a + (b - a) * f64::from(i) / 120.0).collect()
}

fn r_squared(y: &[f64], fitted: &[f64]) -> f64 {
    let m = mean(y);
    1.0 - y.iter().zip(fitted).map(|(y, f)| (y - f).powi(2)).sum::<f64>() / y.iter().map(|y| (y - m).powi(2)).sum::<f64>()
}

pub(crate) fn normal_residuals(e: &[f64]) -> Option<AssumptionCheck> {
    let (test, r) = recommended(e).ok()?;
    let ok = r.p_value >= 0.05;
    let mut c = check("normality", t!("Normalidad de los residuos"), if ok { Status::Ok } else { Status::Warn }, tf!("{}: {}. {}", test, p_value(r.p_value), if ok { t!("Los residuos son compatibles con una normal.") } else { t!("Los residuos se apartan de la normal: los intervalos son aproximados.") }));
    c.p_value = Some(r.p_value);
    c.statistic = Some(r.statistic);
    Some(c)
}

/// Pure error against lack of fit, when some `x` is repeated.
/// Returns F, its degrees of freedom and the p-value.
fn lack_of_fit(x: &[f64], y: &[f64], sse: f64, p: usize) -> Option<(f64, f64, f64, f64)> {
    let mut groups: BTreeMap<u64, Vec<f64>> = BTreeMap::new();
    x.iter().zip(y).for_each(|(x, y)| groups.entry(x.to_bits()).or_default().push(*y));
    let pure: f64 = groups.values().map(|g| g.iter().map(|v| (v - mean(g)).powi(2)).sum::<f64>()).sum();
    let (d1, d2) = (groups.len() as f64 - p as f64, (x.len() - groups.len()) as f64);
    (d1 > 0.0 && d2 > 0.0 && pure > 0.0).then(|| {
        let f = ((sse - pure).max(0.0) / d1) / (pure / d2);
        (f, d1, d2, f_sf(f, d1, d2))
    })
}

fn lack_check(x: &[f64], y: &[f64], sse: f64, p: usize) -> AssumptionCheck {
    match lack_of_fit(x, y, sse, p) {
        Some((f, _, _, q)) => {
            let ok = q >= 0.05;
            let mut c = check("lack_of_fit", t!("Falta de ajuste"), if ok { Status::Ok } else { Status::Violated }, if ok { tf!("Los valores repetidos de X no muestran falta de ajuste ({}).", p_value(q)) } else { tf!("La curva no recoge toda la forma de los datos ({}); prueba otro modelo.", p_value(q)) });
            (c.statistic, c.p_value) = (Some(f), Some(q));
            c
        }
        None => check("lack_of_fit", t!("Falta de ajuste"), Status::Ok, t!("No se puede contrastar porque no hay valores repetidos de X.")),
    }
}

// ------------------------------------------------------ models that become a line

#[derive(Debug, Clone, Copy, PartialEq)]
enum Turn {
    Same,
    Sqrt,
    Log,
    Inverse,
    Square,
    Logit,
    Probit,
}

impl Turn {
    fn forward(self, v: f64) -> f64 {
        match self {
            Turn::Same => v,
            Turn::Sqrt => v.sqrt(),
            Turn::Log => v.ln(),
            Turn::Inverse => 1.0 / v,
            Turn::Square => v * v,
            Turn::Logit => (v / (1.0 - v)).ln(),
            Turn::Probit if v > 0.0 && v < 1.0 => norm_quantile(v),
            Turn::Probit => f64::NAN,
        }
    }
    fn back(self, v: f64) -> f64 {
        match self {
            Turn::Same => v,
            Turn::Sqrt | Turn::Square if v < 0.0 => f64::NAN,
            Turn::Sqrt => v * v,
            Turn::Log => v.exp(),
            Turn::Inverse => 1.0 / v,
            Turn::Square => v.sqrt(),
            Turn::Logit => 1.0 / (1.0 + (-v).exp()),
            Turn::Probit => norm_cdf(v),
        }
    }
    /// Columns where the transformation exists: a square only undoes itself for positive values.
    fn admits(self, v: &[f64], response: bool) -> bool {
        match self {
            Turn::Same => true,
            Turn::Sqrt => v.iter().all(|v| *v >= 0.0),
            Turn::Log => v.iter().all(|v| *v > 0.0),
            Turn::Inverse => v.iter().all(|v| *v > 0.0) || v.iter().all(|v| *v < 0.0),
            Turn::Square => !response || v.iter().all(|v| *v >= 0.0),
            Turn::Logit | Turn::Probit => v.iter().all(|v| *v > 0.0 && *v < 1.0),
        }
    }
}

/// Key, name, transformation of the response and of the variable.
fn curves() -> [(&'static str, &'static str, Turn, Turn); 27] {
    use Turn::*;
    [
        ("linear", t!("Lineal"), Same, Same),
        ("sqrt_y", t!("Raíz de Y"), Sqrt, Same),
        ("exponential", t!("Exponencial"), Log, Same),
        ("reciprocal_y", t!("Inverso de Y"), Inverse, Same),
        ("squared_y", t!("Cuadrado de Y"), Square, Same),
        ("sqrt_x", t!("Raíz de X"), Same, Sqrt),
        ("double_sqrt", t!("Doble raíz"), Sqrt, Sqrt),
        ("log_y_sqrt_x", t!("Log de Y, raíz de X"), Log, Sqrt),
        ("reciprocal_y_sqrt_x", t!("Inverso de Y, raíz de X"), Inverse, Sqrt),
        ("squared_y_sqrt_x", t!("Cuadrado de Y, raíz de X"), Square, Sqrt),
        ("log_x", t!("Logarítmico de X"), Same, Log),
        ("sqrt_y_log_x", t!("Raíz de Y, log de X"), Sqrt, Log),
        ("multiplicative", t!("Potencial"), Log, Log),
        ("reciprocal_y_log_x", t!("Inverso de Y, log de X"), Inverse, Log),
        ("squared_y_log_x", t!("Cuadrado de Y, log de X"), Square, Log),
        ("reciprocal_x", t!("Inverso de X"), Same, Inverse),
        ("sqrt_y_reciprocal_x", t!("Raíz de Y, inverso de X"), Sqrt, Inverse),
        ("s_curve", t!("Curva S"), Log, Inverse),
        ("double_reciprocal", t!("Doble inverso"), Inverse, Inverse),
        ("squared_y_reciprocal_x", t!("Cuadrado de Y, inverso de X"), Square, Inverse),
        ("squared_x", t!("Cuadrado de X"), Same, Square),
        ("sqrt_y_squared_x", t!("Raíz de Y, cuadrado de X"), Sqrt, Square),
        ("log_y_squared_x", t!("Log de Y, cuadrado de X"), Log, Square),
        ("reciprocal_y_squared_x", t!("Inverso de Y, cuadrado de X"), Inverse, Square),
        ("double_squared", t!("Doble cuadrado"), Square, Square),
        ("logistic", t!("Logístico"), Logit, Same),
        ("log_probit", t!("Log probit"), Probit, Log),
    ]
}

/// Name inside a sentence: only its first letter changes.
fn lower(name: &str) -> String {
    let mut c = name.chars();
    c.next().map_or(String::new(), |f| f.to_lowercase().chain(c).collect())
}

fn written(key: Turn, line: &str) -> String {
    match key {
        Turn::Same => line.into(),
        Turn::Sqrt => format!("({line})²"),
        Turn::Log => format!("exp({line})"),
        Turn::Inverse => format!("1/({line})"),
        Turn::Square => format!("√({line})"),
        Turn::Logit => format!("1/(1 + exp(−({line})))"),
        Turn::Probit => format!("Φ({line})"),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SimpleParams {
    /// Variable explicativa.
    pub x: String,
    /// Respuesta.
    pub y: String,
    /// `auto` o uno de los 27 modelos, como `linear`, `exponential`, `multiplicative` o `s_curve`.
    #[serde(default)]
    pub model: String,
    #[serde(default = "default_alpha")]
    pub alpha: f64,
}

struct Line {
    a: f64,
    b: f64,
    r: f64,
    /// Of the transformed response, and of the original one.
    r2: f64,
    r2_original: f64,
    sigma: f64,
    fitted: Vec<f64>,
}

fn straight(x: &[f64], y: &[f64], gx: Turn, gy: Turn) -> Option<Line> {
    if !gx.admits(x, false) || !gy.admits(y, true) {
        return None;
    }
    let (u, v): (Vec<f64>, Vec<f64>) = x.iter().zip(y).map(|(x, y)| (gx.forward(*x), gy.forward(*y))).unzip();
    let (mu, mv) = (mean(&u), mean(&v));
    let s = |a: &[f64], ma: f64, b: &[f64], mb: f64| a.iter().zip(b).map(|(a, b)| (a - ma) * (b - mb)).sum::<f64>();
    let (suu, svv, suv) = (s(&u, mu, &u, mu), s(&v, mv, &v, mv), s(&u, mu, &v, mv));
    let good = |v: f64| v.is_finite() && v > 0.0;
    if !good(suu) || !good(svv) {
        return None;
    }
    let (b, r) = (suv / suu, suv / (suu * svv).sqrt());
    let a = mv - b * mu;
    let fitted: Vec<f64> = u.iter().map(|u| gy.back(a + b * u)).collect();
    let n = x.len() as f64;
    Some(Line { a, b, r, r2: r * r, r2_original: r_squared(y, &fitted), sigma: (svv * (1.0 - r * r).max(0.0) / (n - 2.0)).sqrt(), fitted })
}

pub fn simple(t: &Table, p: &SimpleParams, _: &RunContext) -> Result<AnalysisResult> {
    check_alpha(p.alpha)?;
    let (_, x, y) = pairs(t, &p.x, &p.y, 3)?;
    let mut all: Vec<_> = curves().into_iter().filter_map(|c| straight(&x, &y, c.3, c.2).map(|l| (c, l))).collect();
    let rank = |l: &Line| if l.r2_original.is_finite() { l.r2_original } else { f64::NEG_INFINITY };
    all.sort_by(|a, b| rank(&b.1).total_cmp(&rank(&a.1)));
    let chosen = match p.model.as_str() {
        "" | "auto" => 0,
        m => {
            if !curves().iter().any(|c| c.0 == m) {
                return Err(StatError::invalid(tf!("No existe el modelo «{}».", m)));
            }
            all.iter().position(|c| c.0 .0 == m).ok_or_else(|| StatError::invalid(t!("Ese modelo no se puede usar con estos datos: su transformación no existe para todos los valores.")))?
        }
    };
    let ((key, name, gy, gx), l) = &all[chosen];
    let n = x.len();
    let df = n as f64 - 2.0;
    let u: Vec<f64> = x.iter().map(|v| gx.forward(*v)).collect();
    let v: Vec<f64> = y.iter().map(|v| gy.forward(*v)).collect();
    let mu = mean(&u);
    let suu: f64 = u.iter().map(|u| (u - mu).powi(2)).sum();
    let q = t_quantile(1.0 - p.alpha / 2.0, df);
    let mut out = AnalysisResult::new(Module::Models, tf!("Regresión simple · {}", p.y));
    out.subtitle = tf!("Modelo {} con {}", lower(name), p.x);
    let term = match gx {
        Turn::Same => p.x.clone(),
        Turn::Sqrt => format!("√{}", p.x),
        Turn::Log => format!("ln({})", p.x),
        Turn::Square => format!("{}²", p.x),
        _ => String::new(),
    };
    let sign = if l.b < 0.0 { "−" } else { "+" };
    let line = if *gx == Turn::Inverse { format!("{} {sign} {}/{}", coefficient(l.a), coefficient(l.b.abs()), p.x) } else { format!("{} {sign} {}·{term}", coefficient(l.a), coefficient(l.b.abs())) };
    out.equation = format!("{} = {}", p.y, written(*gy, &line));
    let e: Vec<f64> = v.iter().zip(&u).map(|(v, u)| v - l.a - l.b * u).collect();
    let sse: f64 = e.iter().map(|e| e * e).sum();
    let se_b = l.sigma / suu.sqrt();
    let se_a = l.sigma * (1.0 / n as f64 + mu * mu / suu).sqrt();
    let pv = t_two_sided(l.b / se_b, df);
    out.metrics = vec![
        Metric::new("r", t!("Correlación"), l.r),
        Metric::new("r2", t!("R² (escala transformada)"), l.r2),
        Metric::new("r2_original", t!("R² (escala original)"), l.r2_original),
        Metric::new("p_value", t!("Valor p"), pv).format(Nf::PValue).tone(if pv < 0.05 { Status::Ok } else { Status::Warn }),
        Metric::new("sigma", t!("Error est. residual"), l.sigma),
        Metric::new("n", t!("Observaciones"), n).format(Nf::Integer),
    ];
    let level = pct(1.0 - p.alpha, 0);
    let mut c = ResultTable::new("coefficients", t!("Coeficientes"), &[(t!("Término"), Nf::Auto), (t!("Estimación"), Nf::Auto), (t!("Error est."), Nf::Auto), ("t", Nf::Auto), (t!("Valor p"), Nf::PValue), (&tf!("IC {} inf.", level), Nf::Auto), (&tf!("IC {} sup.", level), Nf::Auto)]);
    for (name, b, se) in [(t!("Ordenada"), l.a, se_a), (t!("Pendiente"), l.b, se_b)] {
        c.push(vec![name.into(), b.into(), se.into(), (b / se).into(), t_two_sided(b / se, df).into(), (b - q * se).into(), (b + q * se).into()]);
    }
    out.tables.push(c);
    let mut m = ResultTable::new("models", t!("Comparación de modelos"), &[(t!("Modelo"), Nf::Auto), (t!("Correlación"), Nf::Auto), (t!("R² (escala transformada)"), Nf::Percent), (t!("R² (escala original)"), Nf::Percent)]);
    for (k, (c, l)) in all.iter().enumerate() {
        m.push(vec![c.1.into(), l.r.into(), l.r2.into(), Cell::from(l.r2_original)]);
        if k == chosen {
            m.strong.push(k);
        }
    }
    out.tables.push(m);
    let gx_values = grid(&x);
    let mut limits: [Vec<f64>; 5] = Default::default();
    for x0 in &gx_values {
        let u0 = gx.forward(*x0);
        let h = 1.0 / n as f64 + (u0 - mu).powi(2) / suu;
        let at = l.a + l.b * u0;
        let half = |h: f64| q * l.sigma * h.sqrt();
        let sides = |half: f64| {
            let (a, b) = (gy.back(at - half), gy.back(at + half));
            (a.min(b), a.max(b))
        };
        let ((cl, ch), (pl, ph)) = (sides(half(h)), sides(half(1.0 + h)));
        for (k, v) in [gy.back(at), cl, ch, pl, ph].into_iter().enumerate() {
            limits[k].push(v);
        }
    }
    out.charts.push(
        Chart::new(
            "fit",
            tf!("Modelo {} con bandas de confianza y predicción", lower(name)),
            scatter(vec![PointSet::new(t!("Observaciones"), &x, &y)], vec![LineSeries::new(t!("Ajuste"), &gx_values, &limits[0])], vec![Band::new(t!("Predicción"), &gx_values, &limits[3], &limits[4]), Band::new(t!("Confianza"), &gx_values, &limits[1], &limits[2])], vec![]),
        )
        .labels(&p.x, &p.y),
    );
    let best = all.iter().take(4).enumerate().map(|(i, (c, _))| {
        let y: Vec<f64> = gx_values.iter().map(|x| c.2.back(all[i].1.a + all[i].1.b * c.3.forward(*x))).collect();
        LineSeries::new(c.1, &gx_values, &y)
    });
    out.charts.push(Chart::new("best", t!("Los cuatro modelos que mejor ajustan"), scatter(vec![PointSet::new(t!("Observaciones"), &x, &y)], best.collect(), vec![], vec![])).labels(&p.x, &p.y));
    let lev: Vec<f64> = u.iter().map(|u| 1.0 / n as f64 + (u - mu).powi(2) / suu).collect();
    let r: Vec<f64> = e.iter().zip(&lev).map(|(e, h)| e / (l.sigma * (1.0 - h).max(1e-12).sqrt())).collect();
    let line_values: Vec<f64> = u.iter().map(|u| l.a + l.b * u).collect();
    residual_charts(&mut out, &line_values, &e, &r);
    out.assumptions.extend(normal_residuals(&r));
    out.assumptions.push(lack_check(&x, &v, sse, 2));
    out.interpretation.push(tf!("El modelo {} explica el {} de la variación de {} en sus unidades originales.", lower(name), pct(l.r2_original, 1), p.y));
    out.interpretation.push(if pv < 0.05 { tf!("La relación con {} es significativa ({}).", p.x, p_value(pv)) } else { tf!("No hay evidencia de relación con {} ({}).", p.x, p_value(pv)) });
    out.interpretation.push(t!("Los modelos se ordenan por el R² en la escala original, porque los R² de respuestas transformadas de distinta forma no son comparables.").into());
    out.payload = json!({ "model": key, "a": l.a, "b": l.b, "fit": fit_summary(&out.title, &out.subtitle, "models.simple", &p.y, &y, &l.fitted, 2) });
    Ok(out)
}

// ------------------------------------------------------------------- polynomial

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PolynomialParams {
    pub x: String,
    pub y: String,
    /// Grado del polinomio, de 1 a 8.
    #[serde(default = "default_degree")]
    pub degree: usize,
    #[serde(default = "default_alpha")]
    pub alpha: f64,
}

/// Fits on a centred and scaled variable, which keeps high degrees stable,
/// and returns the coefficients of `x` with their covariance factor.
struct Poly {
    center: f64,
    half: f64,
    scaled: Vec<f64>,
    scaled_inv: Mat<f64>,
    beta: Vec<f64>,
    se: Vec<f64>,
    fitted: Vec<f64>,
    sse: f64,
}

impl Poly {
    fn new(x: &[f64], y: &[f64], degree: usize) -> Result<Self> {
        let (lo, hi) = x.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
        let (center, half) = ((lo + hi) / 2.0, (hi - lo) / 2.0);
        let k = degree + 1;
        let cols: Vec<Vec<f64>> = (0..k).map(|j| x.iter().map(|x| ((x - center) / half).powi(j as i32)).collect()).collect();
        let (scaled, inv) = least_squares(from_columns(&cols).as_ref(), y, t!("la regresión polinomial"))?;
        // ((x - c)/h)^j written in powers of x.
        let binomial = |n: usize, r: usize| (0..r).fold(1.0, |a, i| a * (n - i) as f64 / (i + 1) as f64);
        let m = |i: usize, j: usize| if i > j { 0.0 } else { binomial(j, i) * (-center).powi((j - i) as i32) / half.powi(j as i32) };
        let beta = (0..k).map(|i| (0..k).map(|j| m(i, j) * scaled[j]).sum()).collect();
        let fitted: Vec<f64> = (0..x.len()).map(|r| (0..k).map(|j| cols[j][r] * scaled[j]).sum()).collect();
        let sse: f64 = y.iter().zip(&fitted).map(|(y, f)| (y - f).powi(2)).sum();
        let s2 = sse / (x.len() - k) as f64;
        let se = (0..k).map(|i| (0..k).map(|a| (0..k).map(|b| m(i, a) * inv[(a, b)] * m(i, b)).sum::<f64>()).sum::<f64>().max(0.0)).map(|v| (v * s2).sqrt()).collect();
        Ok(Self { center, half, scaled, scaled_inv: inv, beta, se, fitted, sse })
    }
    /// Value and variance factor at a point.
    fn at(&self, x: f64) -> (f64, f64) {
        let z: Vec<f64> = (0..self.scaled.len()).map(|j| ((x - self.center) / self.half).powi(j as i32)).collect();
        let h = z.iter().enumerate().map(|(a, u)| z.iter().enumerate().map(|(b, v)| u * self.scaled_inv[(a, b)] * v).sum::<f64>()).sum();
        (z.iter().zip(&self.scaled).map(|(z, b)| z * b).sum(), h)
    }
}

pub fn polynomial(t: &Table, p: &PolynomialParams, _: &RunContext) -> Result<AnalysisResult> {
    check_alpha(p.alpha)?;
    if !(1..=8).contains(&p.degree) {
        return Err(StatError::invalid(t!("El grado debe estar entre 1 y 8.")));
    }
    let (_, x, y) = pairs(t, &p.x, &p.y, p.degree + 2)?;
    let distinct = x.iter().map(|v| v.to_bits()).collect::<BTreeSet<_>>().len();
    if distinct <= p.degree {
        return Err(StatError::invalid(tf!("Un polinomio de grado {} necesita al menos {} valores distintos de X.", p.degree, p.degree + 1)));
    }
    let (n, k) = (x.len(), p.degree + 1);
    let df = (n - k) as f64;
    let f = Poly::new(&x, &y, p.degree)?;
    let my = mean(&y);
    let sst: f64 = y.iter().map(|y| (y - my).powi(2)).sum();
    let s2 = f.sse / df;
    let stat = ((sst - f.sse) / p.degree as f64) / s2;
    let pv = f_sf(stat, p.degree as f64, df);
    let r2 = 1.0 - f.sse / sst;
    let mut out = AnalysisResult::new(Module::Models, tf!("Regresión polinomial · {}", p.y));
    out.subtitle = tf!("Grado {} en {}", p.degree, p.x);
    let power = |j: usize| if j == 1 { p.x.clone() } else { format!("{}^{j}", p.x) };
    let mut names = vec![t!("(Intercepto)").to_string()];
    names.extend((1..k).map(power));
    out.equation = crate::effects::equation(&p.y, names.iter().map(String::as_str).zip(f.beta.iter().copied()));
    out.metrics = vec![
        Metric::new("r2", "R²", r2),
        Metric::new("adj_r2", t!("R² ajustado"), 1.0 - s2 / (sst / (n as f64 - 1.0))),
        Metric::new("f", "F", stat),
        Metric::new("f_p", "p (F)", pv).format(Nf::PValue),
        Metric::new("sigma", t!("Error est. residual"), s2.sqrt()),
        Metric::new("aic", "AIC", aic(f.sse, n, k)),
        Metric::new("n", t!("Observaciones"), n).format(Nf::Integer),
    ];
    let q = t_quantile(1.0 - p.alpha / 2.0, df);
    let level = pct(1.0 - p.alpha, 0);
    let mut c = ResultTable::new("coefficients", t!("Coeficientes"), &[(t!("Término"), Nf::Auto), (t!("Estimación"), Nf::Auto), (t!("Error est."), Nf::Auto), ("t", Nf::Auto), (t!("Valor p"), Nf::PValue), (&tf!("IC {} inf.", level), Nf::Auto), (&tf!("IC {} sup.", level), Nf::Auto)]);
    for j in 0..k {
        let (b, se) = (f.beta[j], f.se[j]);
        c.push(vec![names[j].as_str().into(), b.into(), se.into(), (b / se).into(), t_two_sided(b / se, df).into(), (b - q * se).into(), (b + q * se).into()]);
    }
    out.tables.push(c);
    // What every degree adds to the previous one, up to one more than chosen.
    let mut d = ResultTable::new("degrees", t!("Qué aporta cada grado"), &[(t!("Grado"), Nf::Integer), (t!("Suma de cuadrados"), Nf::Auto), ("F", Nf::Auto), (t!("Valor p"), Nf::PValue), ("R²", Nf::Percent), (t!("Error est. residual"), Nf::Auto), ("AIC", Nf::Auto)]);
    let (mut last, mut suggested) = (sst, 0);
    for g in 1..=(p.degree + 1).min(8) {
        if distinct <= g || n < g + 3 {
            break;
        }
        let Ok(m) = Poly::new(&x, &y, g) else { break };
        let left = (n - g - 1) as f64;
        let stat = (last - m.sse).max(0.0) / (m.sse / left);
        let q = f_sf(stat, 1.0, left);
        if q < p.alpha {
            suggested = g;
        }
        d.push(vec![g.into(), (last - m.sse).into(), stat.into(), q.into(), (1.0 - m.sse / sst).into(), (m.sse / left).sqrt().into(), aic(m.sse, n, g + 1).into()]);
        last = m.sse;
    }
    out.tables.push(d);
    let g = grid(&x);
    let mut limits: [Vec<f64>; 5] = Default::default();
    for x0 in &g {
        let (m, h) = f.at(*x0);
        let (a, b) = (q * (s2 * h).sqrt(), q * (s2 * (1.0 + h)).sqrt());
        for (k, v) in [m, m - a, m + a, m - b, m + b].into_iter().enumerate() {
            limits[k].push(v);
        }
    }
    out.charts.push(
        Chart::new("fit", t!("Curva ajustada con bandas de confianza y predicción"), scatter(vec![PointSet::new(t!("Observaciones"), &x, &y)], vec![LineSeries::new(t!("Ajuste"), &g, &limits[0])], vec![Band::new(t!("Predicción"), &g, &limits[3], &limits[4]), Band::new(t!("Confianza"), &g, &limits[1], &limits[2])], vec![]))
            .labels(&p.x, &p.y),
    );
    let e: Vec<f64> = y.iter().zip(&f.fitted).map(|(y, f)| y - f).collect();
    let r: Vec<f64> = e.iter().zip(&x).map(|(e, x)| e / (s2 * (1.0 - f.at(*x).1).max(1e-12)).sqrt()).collect();
    residual_charts(&mut out, &f.fitted, &e, &r);
    out.assumptions.extend(normal_residuals(&r));
    let mut lack = lack_check(&x, &y, f.sse, k);
    if lack.status == Status::Violated && p.degree < 8 {
        lack.action = action(t!("Subir un grado"), "models.polynomial", json!({ "degree": p.degree + 1 }));
    }
    out.assumptions.push(lack);
    out.interpretation.push(tf!("El polinomio de grado {} explica el {} de la variación de {} ({}).", p.degree, pct(r2, 1), p.y, p_value(pv)));
    out.interpretation.push(match suggested {
        0 => t!("Ningún grado mejora de forma significativa a la media.").to_string(),
        g if g == p.degree => tf!("El grado {} es el último que aporta una mejora significativa.", g),
        g if g < p.degree => tf!("Con el grado {} bastaría: los superiores no aportan una mejora significativa.", g),
        g => tf!("El grado {} todavía mejora el ajuste de forma significativa.", g),
    });
    if p.degree == 2 {
        let v = -f.beta[1] / (2.0 * f.beta[2]);
        if v >= g[0] && v <= g[g.len() - 1] {
            out.interpretation.push(if f.beta[2] < 0.0 { tf!("La curva alcanza su máximo, {}, con {} = {}.", auto(f.at(v).0), p.x, auto(v)) } else { tf!("La curva alcanza su mínimo, {}, con {} = {}.", auto(f.at(v).0), p.x, auto(v)) });
        }
    }
    out.payload = json!({ "fit": fit_summary(&out.title, &out.subtitle, "models.polynomial", &p.y, &y, &f.fitted, k) });
    Ok(out)
}

// -------------------------------------------------------------------- nonlinear

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NonlinearParams {
    pub response: String,
    /// Expresión con columnas y parámetros, como `a*(1 - exp(-b*tiempo))`. Los nombres que no son columnas son parámetros.
    pub expression: String,
    /// Valores iniciales, como `a = 500; b = 0.0001`. Los que falten se buscan.
    #[serde(default)]
    pub start: String,
    #[serde(default = "default_alpha")]
    pub alpha: f64,
}

/// Values of `a = 1; b = 2,5`.
pub fn parse_start(s: &str) -> Result<BTreeMap<String, f64>> {
    s.split([';', '\n'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| {
            let bad = || StatError::invalid(tf!("No se entiende «{}»: escribe los valores iniciales como a = 1; b = 0.5.", p));
            let (k, v) = p.split_once('=').ok_or_else(bad)?;
            let v: f64 = v.trim().replace(',', ".").parse().map_err(|_| bad())?;
            if !v.is_finite() {
                return Err(bad());
            }
            Ok((k.trim().trim_matches('`').to_string(), v))
        })
        .collect()
}

/// The expression with the estimates in place of the parameters.
fn replaced(expression: &str, names: &[String], values: &[f64]) -> String {
    let (mut out, mut word, mut quoted) = (String::new(), String::new(), false);
    for c in expression.chars().chain(['\0']) {
        if !quoted && (c.is_alphanumeric() || c == '_' || (c == '.' && !word.is_empty())) {
            word.push(c);
            continue;
        }
        match names.iter().position(|n| *n == word) {
            Some(i) if values[i] < 0.0 => out += &format!("(−{})", coefficient(-values[i])),
            Some(i) => out += &coefficient(values[i]),
            None => out += &word,
        }
        word.clear();
        quoted ^= c == '`';
        if c != '\0' {
            out.push(c);
        }
    }
    out
}

struct Curve<'a> {
    f: &'a dyn Fn(&[f64], usize) -> f64,
    y: &'a [f64],
}

struct Solution {
    b: Vec<f64>,
    sse: f64,
    iterations: usize,
    converged: bool,
    /// Inverse of J'J, and J itself by columns.
    inv: Mat<f64>,
    jacobian: Vec<Vec<f64>>,
}

impl Curve<'_> {
    fn residuals(&self, b: &[f64]) -> Vec<f64> {
        self.y.iter().enumerate().map(|(i, y)| y - (self.f)(b, i)).collect()
    }
    fn sse(&self, b: &[f64]) -> f64 {
        let s: f64 = self.residuals(b).iter().map(|e| e * e).sum();
        if s.is_nan() { f64::INFINITY } else { s }
    }
    fn jacobian(&self, b: &[f64]) -> Vec<Vec<f64>> {
        (0..b.len())
            .map(|j| {
                let h = 6e-6 * b[j].abs().max(1e-8);
                let (mut up, mut down) = (b.to_vec(), b.to_vec());
                up[j] += h;
                down[j] -= h;
                (0..self.y.len()).map(|i| ((self.f)(&up, i) - (self.f)(&down, i)) / (up[j] - down[j])).collect()
            })
            .collect()
    }
    /// Levenberg-Marquardt with the damping scaled by each parameter.
    fn solve(&self, start: &[f64], iterations: usize) -> Option<Solution> {
        let k = start.len();
        let (mut b, mut sse) = (start.to_vec(), self.sse(start));
        if !sse.is_finite() {
            return None;
        }
        let (mut damping, mut converged, mut it) = (1e-3, false, 0);
        let mut jac = self.jacobian(&b);
        while it < iterations && !converged {
            it += 1;
            let e = self.residuals(&b);
            let g: Vec<f64> = jac.iter().map(|c| c.iter().zip(&e).map(|(j, e)| j * e).sum()).collect();
            let a = Mat::from_fn(k, k, |i, j| jac[i].iter().zip(&jac[j]).map(|(a, b)| a * b).sum::<f64>());
            let d: Vec<f64> = (0..k).map(|i| a[(i, i)].sqrt()).collect();
            if d.iter().any(|d| !d.is_finite() || *d == 0.0) {
                return None;
            }
            let mut better = false;
            for _ in 0..40 {
                let m = Mat::from_fn(k, k, |i, j| a[(i, j)] / (d[i] * d[j]) + if i == j { damping } else { 0.0 });
                let step = inverse_spd(m.as_ref(), "").ok().map(|inv| (0..k).map(|i| (0..k).map(|j| inv[(i, j)] * g[j] / d[j]).sum::<f64>() / d[i]).collect::<Vec<_>>());
                if let Some(step) = step {
                    let trial: Vec<f64> = b.iter().zip(&step).map(|(b, s)| b + s).collect();
                    let now = self.sse(&trial);
                    if now <= sse {
                        let small = step.iter().zip(&trial).all(|(s, b)| s.abs() <= 1e-10 * (b.abs() + 1e-10));
                        converged = small || sse - now <= 1e-15 * sse && damping < 1e-2;
                        (b, sse, better) = (trial, now, true);
                        damping = (damping / 10.0).max(1e-14);
                        break;
                    }
                }
                damping *= 10.0;
                if damping > 1e12 {
                    break;
                }
            }
            if !better {
                // No step improves: a minimum to machine precision, if the gradient agrees.
                converged = g.iter().zip(&d).all(|(g, d)| (g / d).abs() <= 1e-5 * sse.sqrt().max(1e-300));
                break;
            }
            jac = self.jacobian(&b);
        }
        let a = Mat::from_fn(k, k, |i, j| jac[i].iter().zip(&jac[j]).map(|(a, b)| a * b).sum::<f64>());
        Some(Solution { inv: inverse_spd(a.as_ref(), "").ok()?, b, sse, iterations: it, converged, jacobian: jac })
    }
}

pub fn nonlinear(t: &Table, p: &NonlinearParams, ctx: &RunContext) -> Result<AnalysisResult> {
    check_alpha(p.alpha)?;
    let e = Expression::parse(&p.expression)?;
    let (used, names): (Vec<String>, Vec<String>) = e.variables().iter().cloned().partition(|v| t.has(v));
    if names.is_empty() {
        return Err(StatError::invalid(t!("La expresión no tiene parámetros: escribe nombres que no sean columnas, como a y b.")));
    }
    if used.is_empty() {
        return Err(StatError::invalid(t!("La expresión no usa ninguna columna de la tabla.")));
    }
    if used.contains(&p.response) {
        return Err(StatError::invalid(t!("La respuesta no puede aparecer en la expresión.")));
    }
    let given = parse_start(&p.start)?;
    if let Some(k) = given.keys().find(|k| !names.contains(k)) {
        return Err(StatError::invalid(tf!("«{}» no es un parámetro de la expresión.", k)));
    }
    let y = t.numeric(&p.response)?;
    let cols: Vec<&[f64]> = used.iter().map(|c| t.numeric(c)).collect::<Result<_>>()?;
    let rows: Vec<usize> = (0..y.len()).filter(|i| y[*i].is_finite() && cols.iter().all(|c| c[*i].is_finite())).collect();
    let (n, k) = (rows.len(), names.len());
    if n <= k {
        return Err(StatError::insufficient(t!("el modelo"), k + 1, n));
    }
    let y: Vec<f64> = rows.iter().map(|i| y[*i]).collect();
    let x: Vec<Vec<f64>> = rows.iter().map(|i| cols.iter().map(|c| c[*i]).collect()).collect();
    let bound = e.bind(|v| used.iter().position(|u| u == v).or_else(|| names.iter().position(|n| n == v).map(|i| i + used.len())))?;
    let value = |b: &[f64], x: &[f64]| bound.eval(&[x, b].concat());
    let model = |b: &[f64], i: usize| value(b, &x[i]);
    let curve = Curve { f: &model, y: &y };
    let missing: Vec<usize> = (0..k).filter(|i| !given.contains_key(&names[*i])).collect();
    let base: Vec<f64> = names.iter().map(|n| given.get(n).copied().unwrap_or(1.0)).collect();
    let best = if missing.is_empty() {
        curve.solve(&base, 500)
    } else {
        if missing.len() > 4 {
            return Err(StatError::invalid(t!("Indica valores iniciales: con más de cuatro parámetros sin ellos la búsqueda no es fiable.")));
        }
        // Starts spread over signs and sizes; the best ones are refined.
        let options = [1.0, -1.0, 0.01, 0.1, 10.0, 100.0, 1000.0, -0.1, -10.0, 0.001];
        let options = &options[..[10, 10, 8, 6][missing.len() - 1]];
        let mut starts: Vec<(f64, Vec<f64>)> = (0..options.len().pow(missing.len() as u32))
            .map(|mut c| {
                let mut b = base.clone();
                for i in &missing {
                    b[*i] = options[c % options.len()];
                    c /= options.len();
                }
                (curve.sse(&b), b)
            })
            .filter(|s| s.0.is_finite())
            .collect();
        starts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut best: Option<Solution> = None;
        for (_, s) in starts.iter().take(40) {
            ctx.check()?;
            if let Some(s) = curve.solve(s, 200) {
                if best.as_ref().is_none_or(|b| (s.converged, -s.sse) > (b.converged, -b.sse)) {
                    best = Some(s);
                }
            }
        }
        best
    };
    let s = best.ok_or_else(|| StatError::invalid(t!("El ajuste no arranca: la expresión no se puede calcular o sus parámetros no se distinguen entre sí. Prueba otros valores iniciales.")))?;
    let df = (n - k) as f64;
    let s2 = s.sse / df;
    let fitted: Vec<f64> = (0..n).map(|i| model(&s.b, i)).collect();
    let residuals: Vec<f64> = y.iter().zip(&fitted).map(|(y, f)| y - f).collect();
    let r2 = r_squared(&y, &fitted);
    let mut out = AnalysisResult::new(Module::Models, tf!("Regresión no lineal · {}", p.response));
    out.subtitle = p.expression.trim().into();
    out.equation = format!("{} = {}", p.response, replaced(p.expression.trim(), &names, &s.b));
    out.metrics = vec![
        Metric::new("r2", "R²", r2),
        Metric::new("sse", t!("Suma de cuadrados residual"), s.sse),
        Metric::new("sigma", t!("Error est. residual"), s2.sqrt()),
        Metric::new("aic", "AIC", aic(s.sse, n, k)),
        Metric::new("iterations", t!("Iteraciones"), s.iterations).format(Nf::Integer),
        Metric::new("n", t!("Observaciones"), n).format(Nf::Integer),
    ];
    let q = t_quantile(1.0 - p.alpha / 2.0, df);
    let level = pct(1.0 - p.alpha, 0);
    let mut c = ResultTable::new("parameters", t!("Parámetros"), &[(t!("Parámetro"), Nf::Auto), (t!("Estimación"), Nf::Auto), (t!("Error est."), Nf::Auto), (&tf!("IC {} inf.", level), Nf::Auto), (&tf!("IC {} sup.", level), Nf::Auto)]);
    let se: Vec<f64> = (0..k).map(|i| (s2 * s.inv[(i, i)]).sqrt()).collect();
    for i in 0..k {
        c.push(vec![names[i].as_str().into(), s.b[i].into(), se[i].into(), (s.b[i] - q * se[i]).into(), (s.b[i] + q * se[i]).into()]);
    }
    out.tables.push(c);
    let (mut strongest, mut pair) = (0.0f64, (0, 0));
    if k > 1 {
        let mut head = vec![(t!("Parámetro"), Nf::Auto)];
        head.extend(names.iter().map(|n| (n.as_str(), Nf::Auto)));
        let mut m = ResultTable::new("correlations", t!("Correlación entre las estimaciones"), &head).section(Section::Diagnostics);
        for i in 0..k {
            let mut row = vec![Cell::from(names[i].as_str())];
            for j in 0..k {
                let r = s.inv[(i, j)] / (s.inv[(i, i)] * s.inv[(j, j)]).sqrt();
                if i != j && r.abs() > strongest {
                    (strongest, pair) = (r.abs(), (i, j));
                }
                row.push(r.into());
            }
            m.push(row);
        }
        out.tables.push(m);
    }
    if used.len() == 1 {
        let xs: Vec<f64> = x.iter().map(|r| r[0]).collect();
        let g = grid(&xs);
        let mut limits: [Vec<f64>; 5] = Default::default();
        for x0 in &g {
            let m = value(&s.b, &[*x0]);
            let d: Vec<f64> = (0..k)
                .map(|j| {
                    let h = 6e-6 * s.b[j].abs().max(1e-8);
                    let at = |sign: f64| {
                        let mut b = s.b.clone();
                        b[j] += sign * h;
                        value(&b, &[*x0])
                    };
                    (at(1.0) - at(-1.0)) / (2.0 * h)
                })
                .collect();
            let v: f64 = (0..k).map(|a| (0..k).map(|b| d[a] * s.inv[(a, b)] * d[b]).sum::<f64>()).sum::<f64>().max(0.0);
            let (a, b) = (q * (s2 * v).sqrt(), q * (s2 * (1.0 + v)).sqrt());
            for (k, v) in [m, m - a, m + a, m - b, m + b].into_iter().enumerate() {
                limits[k].push(v);
            }
        }
        out.charts.push(
            Chart::new("fit", t!("Curva ajustada con bandas de confianza y predicción"), scatter(vec![PointSet::new(t!("Observaciones"), &xs, &y)], vec![LineSeries::new(t!("Ajuste"), &g, &limits[0])], vec![Band::new(t!("Predicción"), &g, &limits[3], &limits[4]), Band::new(t!("Confianza"), &g, &limits[1], &limits[2])], vec![]))
                .labels(&used[0], &p.response),
        );
    }
    let (lo, hi) = y.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
    out.charts.push(Chart::new("observed_fitted", t!("Observado frente a ajustado"), scatter(vec![PointSet::new(t!("Observaciones"), &fitted, &y)], vec![LineSeries::new(t!("Predicción perfecta"), &[lo, hi], &[lo, hi]).dashed()], vec![], vec![])).labels(t!("Ajustado"), &p.response));
    let r: Vec<f64> = (0..n)
        .map(|i| {
            let h: f64 = (0..k).map(|a| (0..k).map(|b| s.jacobian[a][i] * s.inv[(a, b)] * s.jacobian[b][i]).sum::<f64>()).sum();
            residuals[i] / (s2 * (1.0 - h).max(1e-12)).sqrt()
        })
        .collect();
    residual_charts(&mut out, &fitted, &residuals, &r);
    out.assumptions.push(if s.converged { check("convergence", t!("Convergencia"), Status::Ok, tf!("El ajuste converge en {} iteraciones.", s.iterations)) } else { check("convergence", t!("Convergencia"), Status::Violated, t!("El ajuste no ha convergido: cambia los valores iniciales o simplifica la expresión.")) });
    if strongest > 0.99 {
        out.assumptions.push(check("correlated", t!("Parámetros distinguibles"), Status::Warn, tf!("Las estimaciones de {} y {} están muy correlacionadas ({}): los datos apenas las distinguen.", names[pair.0], names[pair.1], num(strongest, 3))));
    }
    out.assumptions.extend(normal_residuals(&r));
    let zero: Vec<&str> = (0..k).filter(|i| s.b[*i].abs() < q * se[*i]).map(|i| names[i].as_str()).collect();
    out.interpretation.push(tf!("La curva explica el {} de la variación de {}, con un error típico de {}.", pct(r2, 1), p.response, auto(s2.sqrt())));
    if !zero.is_empty() {
        out.interpretation.push(tf!("El intervalo de {} incluye el cero: puede que sobre en la expresión.", zero.join(", ")));
    }
    if !missing.is_empty() {
        out.interpretation.push(t!("Los valores iniciales que faltaban se han buscado probando varios signos y tamaños; si conoces unos razonables, escríbelos para asegurar el mejor ajuste.").into());
    }
    out.payload = json!({ "fit": fit_summary(&out.title, &out.subtitle, "models.nonlinear", &p.response, &y, &fitted, k) });
    Ok(out)
}
