//! Tests about one or two samples: means, medians, variances and proportions.

use crate::analysis::{fitted_histogram, probability_paper, Groups};
use crate::descriptive::{box_group, mean, median, std_dev};
use crate::dist::{chi2_quantile, chi2_sf, f_quantile, f_sf, norm_cdf, norm_quantile, t_cdf, t_quantile};
use crate::nonparametric::{sign_test, signed_rank};
use crate::assumptions;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::format::{auto, num, p_value, pct};
use stataxis_core::{
    t, tf, AnalysisResult, AssumptionCheck, Cell, Chart, ChartData, MeanSeries, Metric, Module, NumberFormat as Nf, Result, ResultTable, StatError, Status, Table,
};
use statrs::distribution::{Beta, ContinuousCDF};
use statrs::function::gamma::ln_gamma;

fn confidence() -> f64 {
    0.95
}
fn one() -> f64 {
    1.0
}
fn half() -> f64 {
    0.5
}

/// Side of the alternative hypothesis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Alternative {
    #[default]
    TwoSided,
    Less,
    Greater,
}

impl Alternative {
    fn sign(self) -> &'static str {
        match self {
            Self::TwoSided => "≠",
            Self::Less => "<",
            Self::Greater => ">",
        }
    }
    /// p-value from both tails of a continuous statistic.
    fn p(self, lower: f64, upper: f64) -> f64 {
        match self {
            Self::TwoSided => (2.0 * lower.min(upper)).min(1.0),
            Self::Less => lower,
            Self::Greater => upper,
        }
    }
    /// Probability left on each side of the interval that matches the test.
    fn tails(self, alpha: f64) -> (Option<f64>, Option<f64>) {
        match self {
            Self::TwoSided => (Some(alpha / 2.0), Some(alpha / 2.0)),
            Self::Less => (None, Some(alpha)),
            Self::Greater => (Some(alpha), None),
        }
    }
}

fn check_confidence(c: f64) -> Result<()> {
    if (0.5..=0.999).contains(&c) {
        Ok(())
    } else {
        Err(StatError::invalid(t!("El nivel de confianza debe estar entre 50 % y 99,9 %.")))
    }
}

struct Test {
    name: &'static str,
    null: String,
    statistic: String,
    p: f64,
}

fn table_of(tests: &[Test], alpha: f64) -> ResultTable {
    let mut t = ResultTable::new(
        "tests",
        t!("Contrastes de hipótesis"),
        &[(t!("Contraste"), Nf::Auto), (t!("Hipótesis nula"), Nf::Auto), (t!("Estadístico"), Nf::Auto), (t!("Valor p"), Nf::PValue), (t!("Decisión"), Nf::Auto)],
    );
    for x in tests {
        t.push(vec![x.name.into(), x.null.as_str().into(), x.statistic.as_str().into(), x.p.into(), if x.p < alpha { t!("Se rechaza") } else { t!("No se rechaza") }.into()]);
    }
    t
}

fn p_metric(key: &str, label: &str, p: f64, alpha: f64) -> Metric {
    Metric::new(key, label, p).format(Nf::PValue).tone(if p < alpha { Status::Ok } else { Status::Warn })
}

fn decision(p: f64, alpha: f64, claim: &str) -> String {
    if p < alpha {
        tf!("Los datos respaldan que {} ({}).", claim, p_value(p))
    } else {
        tf!("Los datos no bastan para afirmar que {} ({}).", claim, p_value(p))
    }
}

/// Text of an interval that can be open on one side.
fn range((a, b): (Option<f64>, Option<f64>)) -> String {
    format!("{}; {}", a.map_or("(-∞".into(), |v| format!("[{}", auto(v))), b.map_or("∞)".into(), |v| format!("{}]", auto(v))))
}
fn limit(v: Option<f64>, open: &str) -> Cell {
    v.map_or(Cell::from(open), Cell::from)
}

// ---------------------------------------------------------------- one sample

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct OneSampleParams {
    /// Columna numérica.
    pub column: String,
    /// Media y mediana que propone la hipótesis nula.
    #[serde(default)]
    pub mean: f64,
    /// Desviación típica que propone la hipótesis nula. Vacío: no se contrasta.
    #[serde(default)]
    pub std: Option<f64>,
    #[serde(default)]
    pub alternative: Alternative,
    #[serde(default = "confidence")]
    pub confidence: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeanTest {
    pub t: f64,
    pub df: f64,
    pub p: f64,
    pub ci: (Option<f64>, Option<f64>),
}

/// Student's t of a difference with its standard error.
fn student(estimate: f64, null: f64, se: f64, df: f64, a: Alternative, alpha: f64) -> MeanTest {
    let t = (estimate - null) / se;
    let (low, high) = a.tails(alpha);
    MeanTest {
        t,
        df,
        p: a.p(t_cdf(t, df), t_cdf(-t, df)),
        ci: (low.map(|q| estimate - t_quantile(1.0 - q, df) * se), high.map(|q| estimate + t_quantile(1.0 - q, df) * se)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpreadTest {
    pub statistic: f64,
    pub p: f64,
    /// Limits of the standard deviation, or of the ratio of variances.
    pub ci: (Option<f64>, Option<f64>),
}

/// Chi-square test of a standard deviation.
pub fn std_test(v: &[f64], sigma: f64, a: Alternative, alpha: f64) -> SpreadTest {
    let df = v.len() as f64 - 1.0;
    let sum = df * std_dev(v).powi(2);
    let x = sum / (sigma * sigma);
    let upper = chi2_sf(x, df);
    let (low, high) = a.tails(alpha);
    SpreadTest {
        statistic: x,
        p: a.p(1.0 - upper, upper),
        ci: (low.map(|q| (sum / chi2_quantile(1.0 - q, df)).sqrt()), high.map(|q| (sum / chi2_quantile(q, df)).sqrt())),
    }
}

/// F test of the ratio of two variances.
pub fn variance_test(a: &[f64], b: &[f64], side: Alternative, alpha: f64) -> SpreadTest {
    let (d1, d2) = (a.len() as f64 - 1.0, b.len() as f64 - 1.0);
    let f = (std_dev(a) / std_dev(b)).powi(2);
    let upper = f_sf(f, d1, d2);
    let (low, high) = side.tails(alpha);
    SpreadTest {
        statistic: f,
        p: side.p(1.0 - upper, upper),
        ci: (low.map(|q| f / f_quantile(1.0 - q, d1, d2)), high.map(|q| f / f_quantile(q, d1, d2))),
    }
}

pub fn one_sample(table: &Table, p: &OneSampleParams) -> Result<AnalysisResult> {
    check_confidence(p.confidence)?;
    if !p.mean.is_finite() || p.std.is_some_and(|s| !(s > 0.0 && s.is_finite())) {
        return Err(StatError::invalid(t!("La media propuesta debe ser un número y la desviación típica propuesta, mayor que cero.")));
    }
    let v = table.numeric_clean(&p.column)?;
    if v.len() < 2 {
        return Err(StatError::insufficient(t!("los contrastes de una muestra"), 2, v.len()));
    }
    let (n, alpha, a) = (v.len(), 1.0 - p.confidence, p.alternative);
    let (m, s) = (mean(&v), std_dev(&v));
    if s <= 0.0 {
        return Err(StatError::invalid(tf!("Todos los valores de «{}» son iguales: no hay variación que contrastar.", p.column)));
    }
    let r = student(m, p.mean, s / (n as f64).sqrt(), n as f64 - 1.0, a, alpha);
    let shifted: Vec<f64> = v.iter().map(|x| x - p.mean).collect();
    let null = auto(p.mean);
    let mut tests = vec![Test { name: t!("t de Student (media)"), null: format!("μ = {null}"), statistic: format!("t = {}", num(r.t, 4)), p: r.p }];
    let sign = sign_test(&shifted);
    if let Some(s) = &sign {
        tests.push(Test { name: t!("Signos (mediana)"), null: tf!("mediana = {}", null), statistic: tf!("{} por encima, {} por debajo", s.above, s.below), p: a.p(s.lower, s.upper) });
    }
    if let Ok(w) = signed_rank(&shifted) {
        tests.push(Test { name: t!("Rangos con signo (mediana)"), null: tf!("mediana = {}", null), statistic: format!("W⁺ = {}", auto(w.statistic)), p: a.p(w.lower, w.upper) });
    }
    let mut out = AnalysisResult::new(Module::Stats, tf!("Contrastes de una muestra · {}", p.column));
    out.subtitle = tf!("Hipótesis alternativa: μ {} {}", a.sign(), null);
    let mut limits = ResultTable::new(
        "intervals",
        &tf!("Estimaciones e intervalos al {}", pct(p.confidence, 0)),
        &[(t!("Parámetro"), Nf::Auto), (t!("Estimación"), Nf::Auto), (t!("Límite inferior"), Nf::Auto), (t!("Límite superior"), Nf::Auto)],
    );
    limits.push(vec![t!("Media").into(), m.into(), limit(r.ci.0, "-∞"), limit(r.ci.1, "∞")]);
    limits.push(vec![t!("Mediana").into(), median(&v).into(), Cell::Null, Cell::Null]);
    out.metrics = vec![
        Metric::new("t", t!("Estadístico t"), r.t),
        Metric::new("df", t!("Grados de libertad"), r.df).format(Nf::Integer),
        p_metric("p_value", t!("Valor p"), r.p, alpha),
        Metric::new("mean", t!("Media"), m),
        Metric::new("std", t!("Desviación típica"), s),
        Metric::new("n", "n", n).format(Nf::Integer),
    ];
    let claim = match a {
        Alternative::TwoSided => tf!("la media de {} es distinta de {}", p.column, null),
        Alternative::Less => tf!("la media de {} es menor que {}", p.column, null),
        Alternative::Greater => tf!("la media de {} es mayor que {}", p.column, null),
    };
    out.interpretation.push(decision(r.p, alpha, &claim));
    out.interpretation.push(tf!("La media es {} y su intervalo al {}, {}.", auto(m), pct(p.confidence, 0), range(r.ci)));
    if let Some(sigma) = p.std {
        let c = std_test(&v, sigma, a, alpha);
        tests.push(Test { name: t!("Chi-cuadrado (desviación típica)"), null: format!("σ = {}", auto(sigma)), statistic: format!("χ² = {}", num(c.statistic, 4)), p: c.p });
        limits.push(vec![t!("Desviación típica").into(), s.into(), limit(c.ci.0, "0"), limit(c.ci.1, "∞")]);
        out.metrics.push(p_metric("p_std", t!("Valor p de la desviación"), c.p, alpha));
        let claim = match a {
            Alternative::TwoSided => tf!("la desviación típica es distinta de {}", auto(sigma)),
            Alternative::Less => tf!("la desviación típica es menor que {}", auto(sigma)),
            Alternative::Greater => tf!("la desviación típica es mayor que {}", auto(sigma)),
        };
        out.interpretation.push(decision(c.p, alpha, &claim));
    }
    let groups: Groups = vec![(p.column.clone(), v.clone())];
    let mut normal = assumptions::normality(&groups, 0.05, None);
    if normal.status == Status::Violated {
        normal.explanation.push_str(t!(" Fíjate en los contrastes de signos y de rangos."));
    } else if p.std.is_some() && normal.status == Status::Warn {
        normal.explanation.push_str(t!(" El contraste de la desviación típica sí es sensible a la falta de normalidad."));
    }
    out.assumptions = vec![normal, assumptions::independence(&v), assumptions::sample_size(&groups)];
    out.tables = vec![table_of(&tests, alpha), limits];
    let mut h = fitted_histogram("histogram", &tf!("Distribución de {}", p.column), &v, None, &[], &p.column);
    if let ChartData::Histogram { markers, .. } = &mut h.data {
        markers.push(stataxis_core::Marker::x(p.mean, format!("H₀: {null}")));
        markers.push(stataxis_core::Marker::x(m, t!("Media")));
    }
    out.charts.push(h);
    let named: Vec<(f64, String)> = v.iter().enumerate().map(|(i, x)| (*x, (i + 1).to_string())).collect();
    out.charts.push(probability_paper("qq", t!("Papel probabilístico normal"), &p.column, &named).0);
    Ok(out)
}

// ---------------------------------------------------------------- two samples

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TwoSampleParams {
    /// Columna numérica con los valores (o con la primera muestra si no hay grupos).
    pub value: String,
    /// Columna que separa las dos muestras.
    #[serde(default)]
    pub group: Option<String>,
    /// Los dos grupos que se comparan, si hay más.
    #[serde(default)]
    pub levels: Vec<String>,
    /// Columna numérica con la segunda muestra, si no hay grupos.
    #[serde(default)]
    pub second: Option<String>,
    /// Las dos columnas miden los mismos individuos.
    #[serde(default)]
    pub paired: bool,
    /// Diferencia de medias que propone la hipótesis nula.
    #[serde(default)]
    pub difference: f64,
    /// Razón de varianzas que propone la hipótesis nula.
    #[serde(default = "one")]
    pub ratio: f64,
    #[serde(default)]
    pub alternative: Alternative,
    #[serde(default = "confidence")]
    pub confidence: f64,
}

/// Said when the user has not chosen which groups to compare.
fn first_two<'a>(group: &str, mut names: impl ExactSizeIterator<Item = &'a str>) -> String {
    let n = names.len();
    tf!("«{}» tiene {} grupos y se comparan los dos primeros, «{}» y «{}». Puedes elegir otros en la configuración.", group, n, names.next().unwrap_or(""), names.next().unwrap_or(""))
}

pub fn two_sample(table: &Table, p: &TwoSampleParams) -> Result<AnalysisResult> {
    check_confidence(p.confidence)?;
    if !p.difference.is_finite() || !(p.ratio > 0.0 && p.ratio.is_finite()) {
        return Err(StatError::invalid(t!("La diferencia propuesta debe ser un número y la razón de varianzas, mayor que cero.")));
    }
    let mut note = None;
    let groups: Groups = match (&p.group, &p.second) {
        (Some(g), _) => {
            let mut all = crate::analysis::labelled_groups(table, &p.value, Some(g))?;
            if !p.levels.is_empty() {
                all.retain(|x| p.levels.contains(&x.0));
            }
            if p.levels.is_empty() && all.len() > 2 {
                note = Some(first_two(g, all.iter().map(|x| x.0.as_str())));
                all.truncate(2);
            }
            if all.len() != 2 {
                return Err(StatError::invalid(tf!("Hacen falta exactamente dos grupos de «{}» y hay {}. Elige los dos que se comparan.", g, all.len())));
            }
            all
        }
        (None, Some(s)) if p.paired => {
            let mut c = table.complete_numeric(&[p.value.clone(), s.clone()])?;
            let b = c.pop().unwrap_or_default();
            vec![(p.value.clone(), c.pop().unwrap_or_default()), (s.clone(), b)]
        }
        (None, Some(s)) => vec![(p.value.clone(), table.numeric_clean(&p.value)?), (s.clone(), table.numeric_clean(s)?)],
        (None, None) => return Err(StatError::invalid(t!("Elige la columna que separa los grupos o una segunda columna numérica."))),
    };
    if p.paired && p.group.is_some() {
        return Err(StatError::invalid(t!("Los datos emparejados deben estar en dos columnas, una por medida.")));
    }
    for g in &groups {
        if g.1.len() < 2 {
            return Err(StatError::insufficient(&g.0, 2, g.1.len()));
        }
    }
    let (x, y) = (&groups[0].1, &groups[1].1);
    let (first, second) = (groups[0].0.as_str(), groups[1].0.as_str());
    let (n1, n2) = (x.len() as f64, y.len() as f64);
    let (alpha, a) = (1.0 - p.confidence, p.alternative);
    let (s1, s2) = (std_dev(x), std_dev(y));
    if s1 <= 0.0 && s2 <= 0.0 {
        return Err(StatError::invalid(t!("Ninguna de las dos muestras tiene variación.")));
    }
    let diff = mean(x) - mean(y);
    let null = auto(p.difference);
    let mut out = AnalysisResult::new(Module::Stats, tf!("Comparación de dos muestras · {} y {}", first, second));
    out.subtitle = tf!("Hipótesis alternativa: μ₁ - μ₂ {} {}", a.sign(), null);
    let mut tests = vec![];
    let hypothesis = format!("μ₁ - μ₂ = {null}");
    let medians = tf!("diferencia mediana = {}", null);
    let mut limits = ResultTable::new(
        "intervals",
        &tf!("Estimaciones e intervalos al {}", pct(p.confidence, 0)),
        &[(t!("Parámetro"), Nf::Auto), (t!("Estimación"), Nf::Auto), (t!("Límite inferior"), Nf::Auto), (t!("Límite superior"), Nf::Auto)],
    );
    let equal = assumptions::homoscedasticity(&groups, 0.05, None);
    let r = if p.paired {
        let d: Vec<f64> = x.iter().zip(y).map(|(a, b)| a - b).collect();
        let s = std_dev(&d);
        if s <= 0.0 {
            return Err(StatError::invalid(t!("La diferencia entre las dos medidas es siempre la misma: no hay nada que contrastar.")));
        }
        let r = student(diff, p.difference, s / n1.sqrt(), n1 - 1.0, a, alpha);
        tests.push(Test { name: t!("t pareada (medias)"), null: hypothesis, statistic: format!("t = {}", num(r.t, 4)), p: r.p });
        let shifted: Vec<f64> = d.iter().map(|v| v - p.difference).collect();
        if let Some(s) = sign_test(&shifted) {
            tests.push(Test { name: t!("Signos (medianas)"), null: medians.clone(), statistic: tf!("{} por encima, {} por debajo", s.above, s.below), p: a.p(s.lower, s.upper) });
        }
        if let Ok(w) = signed_rank(&shifted) {
            tests.push(Test { name: t!("Rangos con signo (medianas)"), null: medians, statistic: format!("W⁺ = {}", auto(w.statistic)), p: a.p(w.lower, w.upper) });
        }
        let differences: Groups = vec![(t!("Diferencias").to_string(), d.clone())];
        out.assumptions = vec![assumptions::normality(&differences, 0.05, None), assumptions::independence(&d), assumptions::sample_size(&differences)];
        limits.push(vec![t!("Diferencia media").into(), diff.into(), limit(r.ci.0, "-∞"), limit(r.ci.1, "∞")]);
        out.charts.push(fitted_histogram("differences", t!("Distribución de las diferencias"), &d, None, &[], t!("Diferencia")));
        r
    } else {
        let df = n1 + n2 - 2.0;
        let pooled = (((n1 - 1.0) * s1 * s1 + (n2 - 1.0) * s2 * s2) / df).sqrt();
        let same = student(diff, p.difference, pooled * (1.0 / n1 + 1.0 / n2).sqrt(), df, a, alpha);
        let (v1, v2) = (s1 * s1 / n1, s2 * s2 / n2);
        let welch_df = (v1 + v2).powi(2) / (v1 * v1 / (n1 - 1.0) + v2 * v2 / (n2 - 1.0));
        let welch = student(diff, p.difference, (v1 + v2).sqrt(), welch_df, a, alpha);
        tests.push(Test { name: t!("t con varianzas iguales"), null: hypothesis.clone(), statistic: format!("t = {}; gl = {}", num(same.t, 4), num(df, 0)), p: same.p });
        tests.push(Test { name: t!("t de Welch (varianzas distintas)"), null: hypothesis, statistic: format!("t = {}; gl = {}", num(welch.t, 4), num(welch_df, 2)), p: welch.p });
        let shifted: Vec<f64> = x.iter().map(|v| v - p.difference).collect();
        if let Ok(u) = crate::nonparametric::mann_whitney_tails(&shifted, y) {
            tests.push(Test { name: "Mann-Whitney", null: medians, statistic: format!("U = {}", auto(u.statistic)), p: a.p(u.lower, u.upper) });
        }
        limits.push(vec![t!("Diferencia de medias (varianzas iguales)").into(), diff.into(), limit(same.ci.0, "-∞"), limit(same.ci.1, "∞")]);
        limits.push(vec![t!("Diferencia de medias (Welch)").into(), diff.into(), limit(welch.ci.0, "-∞"), limit(welch.ci.1, "∞")]);
        out.assumptions = vec![assumptions::normality(&groups, 0.05, None), equal.clone(), assumptions::sample_size(&groups)];
        if equal.status == Status::Ok {
            same
        } else {
            welch
        }
    };
    let f = (s1 > 0.0 && s2 > 0.0).then(|| {
        let scaled: Vec<f64> = y.iter().map(|v| v * p.ratio.sqrt()).collect();
        (variance_test(x, &scaled, a, alpha), variance_test(x, y, a, alpha))
    });
    if let Some((f, plain)) = f.filter(|_| !p.paired) {
        tests.push(Test { name: t!("F (razón de varianzas)"), null: format!("σ₁²/σ₂² = {}", auto(p.ratio)), statistic: format!("F = {}", num(f.statistic, 4)), p: f.p });
        limits.push(vec![t!("Razón de varianzas").into(), plain.statistic.into(), limit(plain.ci.0, "0"), limit(plain.ci.1, "∞")]);
        out.metrics.push(Metric::new("p_variances", t!("Valor p de las varianzas"), f.p).format(Nf::PValue));
    }
    let mut head = vec![
        Metric::new("difference", t!("Diferencia de medias"), diff),
        Metric::new("t", t!("Estadístico t"), r.t),
        Metric::new("df", t!("Grados de libertad"), r.df),
        p_metric("p_value", t!("Valor p"), r.p, alpha),
    ];
    head.append(&mut out.metrics);
    out.metrics = head;
    let more = |s: String| if p.difference == 0.0 { s } else { tf!("{} en más de {}", s, null) };
    let claim = match a {
        Alternative::TwoSided if p.difference == 0.0 => tf!("las medias de {} y {} son distintas", first, second),
        Alternative::TwoSided => tf!("la diferencia entre {} y {} no es {}", first, second, null),
        Alternative::Less => more(tf!("la media de {} es menor que la de {}", first, second)),
        Alternative::Greater => more(tf!("la media de {} es mayor que la de {}", first, second)),
    };
    out.interpretation.push(decision(r.p, alpha, &claim));
    out.interpretation.push(tf!("La diferencia de medias es {} y su intervalo al {}, {}.", auto(diff), pct(p.confidence, 0), range(r.ci)));
    if !p.paired {
        out.interpretation.push(if equal.status == Status::Ok { t!("Las varianzas son compatibles, así que la conclusión usa la t con varianzas iguales.") } else { t!("Las varianzas no parecen iguales, así que la conclusión usa la t de Welch.") }.into());
        if normal_fails(&out.assumptions) {
            out.interpretation.push(t!("El contraste F supone normalidad y aquí no se cumple: no te fíes de su resultado.").into());
        }
    }
    let mut summary = ResultTable::new("summary", t!("Resumen de las muestras"), &[(t!("Muestra"), Nf::Auto), ("n", Nf::Integer), (t!("Media"), Nf::Auto), (t!("Mediana"), Nf::Auto), (t!("Desviación típica"), Nf::Auto)]);
    for (name, v) in &groups {
        summary.push(vec![name.as_str().into(), v.len().into(), mean(v).into(), median(v).into(), std_dev(v).into()]);
    }
    out.tables = vec![table_of(&tests, alpha), limits, summary];
    let label = if p.group.is_some() { p.value.as_str() } else { t!("Valor") };
    out.charts.insert(0, Chart::new("box", t!("Cajas y bigotes"), ChartData::Box { groups: groups.iter().map(|g| box_group(&g.0, &g.1)).collect() }).labels(p.group.as_deref().unwrap_or(""), label));
    out.interpretation.extend(note);
    Ok(out)
}

fn normal_fails(checks: &[AssumptionCheck]) -> bool {
    checks.iter().any(|c| c.key == "normality" && c.status == Status::Violated)
}

// ---------------------------------------------------------------- proportions

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ProportionParams {
    /// Columna con la característica. Vacío: se usan los recuentos.
    #[serde(default)]
    pub column: Option<String>,
    /// Valor de la columna que cuenta como éxito.
    #[serde(default)]
    pub success: Option<String>,
    /// Columna con los dos grupos que se comparan. Vacío: una sola proporción.
    #[serde(default)]
    pub group: Option<String>,
    /// Los dos grupos que se comparan, si hay más.
    #[serde(default)]
    pub levels: Vec<String>,
    /// Éxitos de cada muestra (una o dos), sin columna.
    #[serde(default)]
    pub successes: Vec<f64>,
    /// Tamaño de cada muestra (una o dos), sin columna.
    #[serde(default)]
    pub sizes: Vec<f64>,
    /// Proporción que propone la hipótesis nula con una sola muestra.
    #[serde(default = "half")]
    pub proportion: f64,
    #[serde(default)]
    pub alternative: Alternative,
    #[serde(default = "confidence")]
    pub confidence: f64,
}

/// Limits of one proportion with Clopper and Pearson's exact method.
pub fn exact_limits(x: f64, n: f64, a: Alternative, alpha: f64) -> (f64, f64) {
    let q = |p: f64, a: f64, b: f64| Beta::new(a, b).map(|d| d.inverse_cdf(p)).unwrap_or(f64::NAN);
    let (low, high) = a.tails(alpha);
    (
        low.filter(|_| x > 0.0).map_or(0.0, |v| q(v, x, n - x + 1.0)),
        high.filter(|_| x < n).map_or(1.0, |v| q(1.0 - v, x + 1.0, n - x)),
    )
}

/// One of Wilson's limits, which leaves a probability `q` beyond it.
fn wilson(x: f64, n: f64, q: f64, sign: f64) -> f64 {
    let (z, f) = (norm_quantile(1.0 - q), x / n);
    let half = z * (f * (1.0 - f) / n + z * z / (4.0 * n * n)).sqrt();
    ((f + z * z / (2.0 * n) + sign * half) / (1.0 + z * z / n)).clamp(0.0, 1.0)
}

/// Wilson's limits of one proportion.
pub fn wilson_limits(x: f64, n: f64, a: Alternative, alpha: f64) -> (f64, f64) {
    let (low, high) = a.tails(alpha);
    (low.map_or(0.0, |q| wilson(x, n, q, -1.0)), high.map_or(1.0, |q| wilson(x, n, q, 1.0)))
}

/// Newcombe's limits of a difference of proportions, which join two of Wilson's.
pub fn newcombe_limits((x1, n1): (f64, f64), (x2, n2): (f64, f64), a: Alternative, alpha: f64) -> (f64, f64) {
    let (f1, f2) = (x1 / n1, x2 / n2);
    let (low, high) = a.tails(alpha);
    (
        low.map_or(-1.0, |q| f1 - f2 - (f1 - wilson(x1, n1, q, -1.0)).hypot(wilson(x2, n2, q, 1.0) - f2)),
        high.map_or(1.0, |q| f1 - f2 + (wilson(x1, n1, q, 1.0) - f1).hypot(f2 - wilson(x2, n2, q, -1.0))),
    )
}

/// Exact binomial test; the two-sided one adds the outcomes that are not more likely.
pub fn binomial_test(x: f64, n: f64, p0: f64, a: Alternative) -> f64 {
    let ln = |k: f64| {
        let choose = ln_gamma(n + 1.0) - ln_gamma(k + 1.0) - ln_gamma(n - k + 1.0);
        choose + if k > 0.0 { k * p0.ln() } else { 0.0 } + if k < n { (n - k) * (1.0 - p0).ln() } else { 0.0 }
    };
    let limit = ln(x) + 1e-7;
    (0..=n as u64)
        .map(|k| k as f64)
        .filter(|k| match a {
            Alternative::TwoSided => ln(*k) <= limit,
            Alternative::Less => *k <= x,
            Alternative::Greater => *k >= x,
        })
        .map(|k| ln(k).exp())
        .sum::<f64>()
        .min(1.0)
}

struct Counts {
    names: Vec<String>,
    x: Vec<f64>,
    n: Vec<f64>,
    what: String,
    note: Option<String>,
}

fn counts(table: Option<&Table>, p: &ProportionParams) -> Result<Counts> {
    let Some(column) = &p.column else {
        if p.successes.is_empty() || p.successes.len() > 2 || p.successes.len() != p.sizes.len() {
            return Err(StatError::invalid(t!("Escribe los éxitos y el tamaño de una o dos muestras.")));
        }
        for (x, n) in p.successes.iter().zip(&p.sizes) {
            if !(x.fract() == 0.0 && n.fract() == 0.0 && *x >= 0.0 && *n >= 1.0 && x <= n && *n <= 1e7) {
                return Err(StatError::invalid(t!("Los éxitos y los tamaños deben ser números enteros y los éxitos no pueden superar el tamaño.")));
            }
        }
        let names = (1..=p.sizes.len()).map(|i| tf!("Muestra {}", i)).collect();
        return Ok(Counts { names, x: p.successes.clone(), n: p.sizes.clone(), what: t!("éxitos").into(), note: None });
    };
    let table = table.ok_or_else(|| StatError::invalid(t!("Este análisis necesita una tabla de datos.")))?;
    let f = table.factor(column)?;
    let success = p.success.clone().or_else(|| f.levels.first().cloned()).unwrap_or_default();
    let code = f.levels.iter().position(|l| *l == success).ok_or_else(|| StatError::invalid(tf!("«{}» no es un valor de «{}».", success, column)))?;
    let what = format!("{column} = {success}");
    let Some(group) = &p.group else {
        let valid = f.codes.iter().flatten().count();
        if valid == 0 {
            return Err(StatError::insufficient(column, 1, 0));
        }
        let hits = f.codes.iter().flatten().filter(|c| **c == code).count();
        return Ok(Counts { names: vec![column.clone()], x: vec![hits as f64], n: vec![valid as f64], what, note: None });
    };
    let g = table.factor(group)?;
    let mut all: Vec<(String, f64, f64)> = g.levels.iter().map(|l| (l.clone(), 0.0, 0.0)).collect();
    for (c, k) in f.codes.iter().zip(&g.codes) {
        if let (Some(c), Some(k)) = (c, k) {
            all[*k].2 += 1.0;
            all[*k].1 += f64::from(u8::from(*c == code));
        }
    }
    all.retain(|x| x.2 > 0.0 && (p.levels.is_empty() || p.levels.contains(&x.0)));
    let note = (p.levels.is_empty() && all.len() > 2).then(|| first_two(group, all.iter().map(|x| x.0.as_str())));
    if note.is_some() {
        all.truncate(2);
    }
    if all.len() != 2 {
        return Err(StatError::invalid(tf!("Hacen falta exactamente dos grupos de «{}» y hay {}. Elige los dos que se comparan.", group, all.len())));
    }
    Ok(Counts { names: all.iter().map(|x| x.0.clone()).collect(), x: all.iter().map(|x| x.1).collect(), n: all.iter().map(|x| x.2).collect(), what, note })
}

fn expected(min: f64) -> AssumptionCheck {
    let status = if min >= 5.0 { Status::Ok } else { Status::Violated };
    AssumptionCheck {
        key: "expected_counts".into(),
        name: t!("Tamaño para la aproximación normal").into(),
        status,
        statistic: Some(min),
        p_value: None,
        explanation: if status == Status::Ok {
            tf!("El menor recuento esperado es {}: la aproximación normal es buena.", num(min, 1))
        } else {
            tf!("El menor recuento esperado es {}, por debajo de 5: usa el contraste exacto.", num(min, 1))
        },
        action: None,
    }
}

pub fn proportions(table: Option<&Table>, p: &ProportionParams) -> Result<AnalysisResult> {
    check_confidence(p.confidence)?;
    if !(p.proportion > 0.0 && p.proportion < 1.0) {
        return Err(StatError::invalid(t!("La proporción propuesta debe estar entre 0 y 1.")));
    }
    let c = counts(table, p)?;
    let (alpha, a) = (1.0 - p.confidence, p.alternative);
    let level = pct(p.confidence, 0);
    let share = |v: f64| pct(v, 2);
    let mut tests = vec![];
    let mut out = AnalysisResult::new(Module::Stats, if c.x.len() == 1 { t!("Contraste de una proporción") } else { t!("Comparación de dos proporciones") });
    out.subtitle = c.what.clone();
    let mut samples = ResultTable::new(
        "samples",
        &tf!("Proporciones e intervalos al {}", level),
        &[(t!("Muestra"), Nf::Auto), (t!("Éxitos"), Nf::Integer), ("n", Nf::Integer), (t!("Proporción"), Nf::Percent), (t!("Inferior (exacto)"), Nf::Percent), (t!("Superior (exacto)"), Nf::Percent), (t!("Inferior (Wilson)"), Nf::Percent), (t!("Superior (Wilson)"), Nf::Percent)],
    );
    // With two samples each one gets an ordinary interval.
    let side = if c.x.len() == 1 { a } else { Alternative::TwoSided };
    let mut bars = (vec![], vec![], vec![]);
    for ((name, x), n) in c.names.iter().zip(&c.x).zip(&c.n) {
        let (e, w) = (exact_limits(*x, *n, side, alpha), wilson_limits(*x, *n, side, alpha));
        samples.push(vec![name.as_str().into(), (*x).into(), (*n).into(), (x / n).into(), e.0.into(), e.1.into(), w.0.into(), w.1.into()]);
        bars.0.push(100.0 * x / n);
        bars.1.push(100.0 * w.0);
        bars.2.push(100.0 * w.1);
    }
    let main;
    if c.x.len() == 1 {
        let (x, n, p0) = (c.x[0], c.n[0], p.proportion);
        let f = x / n;
        let z = (f - p0) / (p0 * (1.0 - p0) / n).sqrt();
        main = binomial_test(x, n, p0, a);
        let null = format!("π = {}", share(p0));
        tests.push(Test { name: t!("Binomial exacto"), null: null.clone(), statistic: tf!("{} de {}", num(x, 0), num(n, 0)), p: main });
        tests.push(Test { name: t!("z aproximado"), null, statistic: format!("z = {}", num(z, 4)), p: a.p(norm_cdf(z), norm_cdf(-z)) });
        let e = exact_limits(x, n, a, alpha);
        out.metrics = vec![
            Metric::new("proportion", t!("Proporción"), f).format(Nf::Percent),
            p_metric("p_value", t!("Valor p"), main, alpha),
            Metric::new("low", t!("Límite inferior"), e.0).format(Nf::Percent),
            Metric::new("high", t!("Límite superior"), e.1).format(Nf::Percent),
        ];
        let claim = match a {
            Alternative::TwoSided => tf!("la proporción es distinta del {}", share(p0)),
            Alternative::Less => tf!("la proporción es menor que el {}", share(p0)),
            Alternative::Greater => tf!("la proporción es mayor que el {}", share(p0)),
        };
        out.interpretation = vec![decision(main, alpha, &claim), tf!("Se observa un {} ({} de {}), con un intervalo exacto al {} del {} al {}.", share(f), num(x, 0), num(n, 0), level, share(e.0), share(e.1))];
        out.assumptions.push(expected(n * p0.min(1.0 - p0)));
    } else {
        let (f1, f2) = (c.x[0] / c.n[0], c.x[1] / c.n[1]);
        let (n1, n2) = (c.n[0], c.n[1]);
        let pooled = (c.x[0] + c.x[1]) / (n1 + n2);
        if pooled <= 0.0 || pooled >= 1.0 {
            return Err(StatError::invalid(t!("Las dos proporciones son iguales al 0 % o al 100 %: no hay nada que comparar.")));
        }
        let z = (f1 - f2) / (pooled * (1.0 - pooled) * (1.0 / n1 + 1.0 / n2)).sqrt();
        main = a.p(norm_cdf(z), norm_cdf(-z));
        let null = "π₁ - π₂ = 0".to_string();
        tests.push(Test { name: t!("z de dos proporciones"), null: null.clone(), statistic: format!("z = {}", num(z, 4)), p: main });
        let exact = fisher(c.x[0], n1, c.x[1], n2, a);
        tests.push(Test { name: t!("Exacto de Fisher"), null, statistic: "-".into(), p: exact });
        let d = f1 - f2;
        let ci = newcombe_limits((c.x[0], n1), (c.x[1], n2), a, alpha);
        out.metrics = vec![
            Metric::new("difference", t!("Diferencia de proporciones"), d).format(Nf::Percent),
            p_metric("p_value", t!("Valor p"), main, alpha),
            Metric::new("low", t!("Límite inferior"), ci.0).format(Nf::Percent),
            Metric::new("high", t!("Límite superior"), ci.1).format(Nf::Percent),
            Metric::new("p_exact", t!("Valor p exacto"), exact).format(Nf::PValue),
        ];
        let claim = match a {
            Alternative::TwoSided => tf!("las proporciones de {} y {} son distintas", c.names[0], c.names[1]),
            Alternative::Less => tf!("la proporción de {} es menor que la de {}", c.names[0], c.names[1]),
            Alternative::Greater => tf!("la proporción de {} es mayor que la de {}", c.names[0], c.names[1]),
        };
        out.interpretation = vec![
            decision(main, alpha, &claim),
            tf!("{} frente a {}: una diferencia de {} puntos, con un intervalo al {} de {} a {} puntos.", share(f1), share(f2), num(100.0 * d, 2), level, num(100.0 * ci.0, 2), num(100.0 * ci.1, 2)),
        ];
        out.assumptions.push(expected(n1.min(n2) * pooled.min(1.0 - pooled)));
    }
    out.tables = vec![table_of(&tests, alpha), samples];
    out.charts.push(
        Chart::new(
            "proportions",
            tf!("Proporciones e intervalos de Wilson al {}", level),
            ChartData::Means { categories: c.names, series: vec![MeanSeries { name: t!("Proporción").into(), mean: bars.0, low: bars.1, high: bars.2 }], legend: String::new() },
        )
        .labels(p.group.as_deref().unwrap_or(""), &tf!("% de {}", c.what)),
    );
    out.interpretation.extend(c.note);
    Ok(out)
}

/// Fisher's exact test with any alternative.
pub fn fisher(x1: f64, n1: f64, x2: f64, n2: f64, a: Alternative) -> f64 {
    let ln_choose = |n: f64, k: f64| ln_gamma(n + 1.0) - ln_gamma(k + 1.0) - ln_gamma(n - k + 1.0);
    let total = x1 + x2;
    let ln = |k: f64| ln_choose(n1, k) + ln_choose(n2, total - k) - ln_choose(n1 + n2, total);
    let limit = ln(x1) + 1e-7;
    ((total - n2).max(0.0) as u64..=n1.min(total) as u64)
        .map(|k| k as f64)
        .filter(|k| match a {
            Alternative::TwoSided => ln(*k) <= limit,
            Alternative::Less => *k <= x1,
            Alternative::Greater => *k >= x1,
        })
        .map(|k| ln(k).exp())
        .sum::<f64>()
        .min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stataxis_core::Column;

    // R's `sleep` data: extra hours of sleep with two drugs, ten patients.
    const A: [f64; 10] = [0.7, -1.6, -0.2, -1.2, -0.1, 3.4, 3.7, 0.8, 0.0, 2.0];
    const B: [f64; 10] = [1.9, 0.8, 1.1, 0.1, -0.1, 4.4, 5.5, 1.6, 4.6, 3.4];

    fn table() -> Table {
        Table::new(vec![Column::numeric("a", A.to_vec()), Column::numeric("b", B.to_vec())])
    }
    fn close(a: f64, b: f64) {
        assert!((a - b).abs() <= 1e-9 * b.abs().max(1.0), "{a} != {b}");
    }
    fn p_of(r: &AnalysisResult, row: usize) -> f64 {
        r.tables[0].rows[row][3].as_f64().unwrap()
    }
    fn two(paired: bool, alternative: Alternative, difference: f64) -> AnalysisResult {
        let p = TwoSampleParams { value: "a".into(), group: None, levels: vec![], second: Some("b".into()), paired, difference, ratio: 1.0, alternative, confidence: 0.95 };
        two_sample(&table(), &p).unwrap()
    }

    // The constants of these tests come from scipy 1.18 and statsmodels 0.15.
    #[test]
    fn one_sample_against_references() {
        let at = |alternative| one_sample(&table(), &OneSampleParams { column: "b".into(), mean: 1.0, std: Some(1.5), alternative, confidence: 0.95 }).unwrap();
        let r = at(Alternative::TwoSided);
        close(r.metric("t").unwrap(), 2.1005528498187123);
        for (row, p) in [(0, 0.06505988566809559), (1, 0.34375), (2, 0.1391570153595078), (3, 0.13226721786488693)] {
            close(p_of(&r, row), p);
        }
        close(r.tables[1].rows[0][2].as_f64().unwrap(), 0.8976775393767051);
        let r = at(Alternative::Greater);
        for (row, p) in [(0, 0.032529942834047795), (1, 0.171875), (2, 0.0695785076797539), (3, 0.06613360893244347)] {
            close(p_of(&r, row), p);
        }
        close(r.tables[1].rows[0][2].as_f64().unwrap(), 1.1693340350169197);
        // Without ties the ranks have an exact distribution.
        let exact = signed_rank(&B.map(|v| v - 0.55)).unwrap();
        close(exact.upper, 0.013671875);
        close(exact.lower, 0.990234375);
    }

    #[test]
    fn two_samples_against_references() {
        let r = two(false, Alternative::TwoSided, 0.0);
        for (row, p) in [(0, 0.07918671421593822), (1, 0.0793941401873583), (2, 0.06932757543362658), (3, 0.7427199317260453)] {
            close(p_of(&r, row), p);
        }
        let l = &r.tables[1].rows;
        close(l[1][2].as_f64().unwrap(), -3.3654832307117104);
        close(l[2][2].as_f64().unwrap(), 0.1982970135105394);
        close(l[2][3].as_f64().unwrap(), 3.214122716369867);
        let r = two(false, Alternative::Less, 0.0);
        close(p_of(&r, 0), 0.03959335710796911);
        close(p_of(&r, 2), 0.03466378771681329);
        close(r.tables[1].rows[0][3].as_f64().unwrap(), -0.10762216830039706);
        close(crate::nonparametric::mann_whitney_tails(&A.map(|v| v + 0.013), &B).unwrap().lower, 0.04460477602892464);
        let r = two(true, Alternative::Less, 0.0);
        close(p_of(&r, 0), 0.0014164450986921364);
        close(p_of(&r, 2), 0.004545349007962522);
        close(r.tables[1].rows[0][3].as_f64().unwrap(), -0.8669947329707163);
    }

    #[test]
    fn proportions_against_references() {
        let one = |alternative| {
            let p = ProportionParams { column: None, success: None, group: None, levels: vec![], successes: vec![7.0], sizes: vec![20.0], proportion: 0.5, alternative, confidence: 0.95 };
            proportions(None, &p).unwrap()
        };
        let r = one(Alternative::TwoSided);
        close(p_of(&r, 0), 0.26317596435546875);
        let l = &r.tables[1].rows[0];
        for (c, v) in [(4, 0.15390920478454118), (5, 0.592188534532828), (6, 0.1811918241010821), (7, 0.5671457233147637)] {
            close(l[c].as_f64().unwrap(), v);
        }
        close(p_of(&one(Alternative::Greater), 0), 0.9423408508300781);
        close(binomial_test(3.0, 20.0, 0.3, Alternative::TwoSided), 0.22041826738070913);
        let p = ProportionParams { column: None, success: None, group: None, levels: vec![], successes: vec![15.0, 30.0], sizes: vec![100.0, 110.0], proportion: 0.5, alternative: Alternative::TwoSided, confidence: 0.95 };
        let r = proportions(None, &p).unwrap();
        close(p_of(&r, 0), 0.030410236568874063);
        close(p_of(&r, 1), 0.042633452525551396);
        close(r.metric("low").unwrap(), -0.22909056568656155);
        close(r.metric("high").unwrap(), -0.011317896736879121);
        close(fisher(15.0, 100.0, 30.0, 110.0, Alternative::Less), 0.022311202395586063);
    }

    #[test]
    fn proportions_of_a_column() {
        let t = Table::new(vec![Column::text("ok", &[Some("si"), Some("no"), Some("si"), None, Some("no"), Some("no")]), Column::text("g", &[Some("a"), Some("a"), Some("a"), Some("a"), Some("b"), Some("b")])]);
        let p = ProportionParams { column: Some("ok".into()), success: Some("si".into()), group: Some("g".into()), levels: vec![], successes: vec![], sizes: vec![], proportion: 0.5, alternative: Alternative::TwoSided, confidence: 0.95 };
        let r = proportions(Some(&t), &p).unwrap();
        assert_eq!(r.tables[1].rows[0][1].as_f64(), Some(2.0));
        assert_eq!(r.tables[1].rows[0][2].as_f64(), Some(3.0));
        let r = proportions(Some(&t), &ProportionParams { group: None, ..p }).unwrap();
        assert_eq!(r.metric("proportion"), Some(0.4));
    }
}
