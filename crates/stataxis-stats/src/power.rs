//! Sample size, power and smallest detectable effect of the usual tests, and
//! sample size for a margin of error.

use crate::dist::{chi2_quantile, chi2_sf, f_critical, f_quantile, f_sf, norm_cdf, norm_quantile, t_quantile};
use crate::quality::control::note;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::format::{auto, num, pct};
use stataxis_core::{t, tf, AnalysisResult, Cell, Chart, ChartData, LineSeries, Marker, Metric, Module, NumberFormat as Nf, PointSet, Result, ResultTable, StatError, Status, Table};
use statrs::function::beta::beta_reg;
use statrs::function::gamma::ln_gamma;

const MOST: usize = 10_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PowerTest {
    /// Una media (o diferencias emparejadas) frente a un valor.
    OneMean,
    #[default]
    TwoMeans,
    Anova,
    OneProportion,
    TwoProportions,
    /// Tasa de Poisson por unidad frente a un valor.
    OneRate,
    TwoRates,
    OneSigma,
    TwoSigmas,
    Correlation,
    /// Contraste global de una regresión lineal.
    Regression,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Solve {
    /// Observaciones necesarias.
    #[default]
    Size,
    /// Potencia con una muestra dada.
    Power,
    /// Menor efecto que se detecta.
    Effect,
}

fn confidence() -> f64 {
    0.95
}
fn target() -> f64 {
    0.8
}
fn one() -> f64 {
    1.0
}
fn half() -> f64 {
    0.5
}
fn expected() -> f64 {
    0.6
}
fn sigma_ratio() -> f64 {
    1.5
}
fn correlation() -> f64 {
    0.3
}
fn r2() -> f64 {
    0.13
}
fn three() -> usize {
    3
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PowerParams {
    #[serde(default)]
    pub test: PowerTest,
    #[serde(default)]
    pub solve: Solve,
    /// Contraste de un solo lado, en el sentido del efecto.
    #[serde(default)]
    pub one_sided: bool,
    #[serde(default = "confidence")]
    pub confidence: f64,
    /// Potencia deseada, entre 0 y 1.
    #[serde(default = "target")]
    pub power: f64,
    /// Observaciones de cada grupo (o de la única muestra).
    #[serde(default)]
    pub n: Option<usize>,
    /// Tamaño del segundo grupo dividido entre el del primero.
    #[serde(default = "one")]
    pub ratio: f64,
    /// Diferencia de medias que se quiere detectar.
    #[serde(default = "one")]
    pub difference: f64,
    /// Desviación típica dentro de cada grupo.
    #[serde(default)]
    pub sd: Option<f64>,
    /// Columna de la que se toma la desviación típica.
    #[serde(default)]
    pub column: Option<String>,
    /// Medias de los grupos del ANOVA.
    #[serde(default)]
    pub means: Vec<f64>,
    /// Número de grupos del ANOVA cuando se busca el efecto.
    #[serde(default = "three")]
    pub groups: usize,
    /// Proporción o tasa de referencia (o del primer grupo).
    #[serde(default = "half")]
    pub reference: f64,
    /// Proporción o tasa que se quiere detectar (o del segundo grupo).
    #[serde(default = "expected")]
    pub expected: f64,
    /// Desviación típica dividida entre la de referencia.
    #[serde(default = "sigma_ratio")]
    pub sigma_ratio: f64,
    #[serde(default = "correlation")]
    pub correlation: f64,
    #[serde(default = "r2")]
    pub r2: f64,
    /// Regresores de la regresión.
    #[serde(default = "three")]
    pub predictors: usize,
}

/// P(T <= t) of a noncentral t: the normal probability averaged over the
/// distribution of the estimated standard deviation.
pub fn nct_cdf(t: f64, df: f64, shift: f64) -> f64 {
    const STEPS: usize = 600;
    let spread = 12.0 / (2.0 * df).sqrt();
    let (lo, hi) = ((1.0 - spread).max(0.0), 1.0 + spread);
    let constant = std::f64::consts::LN_2 + 0.5 * df * (0.5 * df).ln() - ln_gamma(0.5 * df);
    let density = |s: f64| if s <= 0.0 { if df == 1.0 { constant.exp() } else { 0.0 } } else { (constant + (df - 1.0) * s.ln() - 0.5 * df * s * s).exp() };
    let h = (hi - lo) / STEPS as f64;
    let sum: f64 = (0..=STEPS)
        .map(|i| {
            let s = lo + h * i as f64;
            let w = if i == 0 || i == STEPS { 1.0 } else if i % 2 == 1 { 4.0 } else { 2.0 };
            w * density(s) * norm_cdf(t * s - shift)
        })
        .sum();
    (sum * h / 3.0).clamp(0.0, 1.0)
}

/// P(F > f) of a noncentral F: a Poisson mixture of central ones.
pub fn ncf_sf(f: f64, d1: f64, d2: f64, lambda: f64) -> f64 {
    if lambda <= 0.0 {
        return f_sf(f, d1, d2);
    }
    let (half, x) = (0.5 * lambda, d1 * f / (d1 * f + d2));
    let width = 10.0 * half.sqrt() + 12.0;
    let (from, to) = ((half - width).max(0.0) as usize, (half + width) as usize);
    // Even the least shifted of the terms that count is out of reach.
    if beta_reg(0.5 * d1 + from as f64, 0.5 * d2, x) < 1e-15 {
        return 1.0;
    }
    let below: f64 = (from..=to)
        .map(|j| {
            let j = j as f64;
            (j * half.ln() - half - ln_gamma(j + 1.0)).exp() * beta_reg(0.5 * d1 + j, 0.5 * d2, x)
        })
        .sum();
    (1.0 - below).clamp(0.0, 1.0)
}

fn binomial_cdf(k: i64, n: i64, p: f64) -> f64 {
    if k < 0 {
        0.0
    } else if k >= n {
        1.0
    } else {
        beta_reg((n - k) as f64, (k + 1) as f64, 1.0 - p)
    }
}

/// Power of the exact binomial test, whose level never exceeds `alpha`.
fn exact_binomial(n: usize, p0: f64, p1: f64, alpha: f64, two: bool) -> f64 {
    let (n, side) = (n as i64, if two { alpha / 2.0 } else { alpha });
    // First k where the condition, which is monotone, holds.
    let first = |ok: &dyn Fn(i64) -> bool| {
        let (mut lo, mut hi) = (0, n + 1);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if ok(mid) { hi = mid } else { lo = mid + 1 }
        }
        lo
    };
    let high = first(&|k| 1.0 - binomial_cdf(k - 1, n, p0) <= side);
    let low = first(&|k| binomial_cdf(k, n, p0) > side) - 1;
    let (above, below) = (1.0 - binomial_cdf(high - 1, n, p1), binomial_cdf(low, n, p1));
    if two { above + below } else if p1 > p0 { above } else { below }
}

/// Decimals of a percentage: none when it is a whole number.
fn places(v: f64) -> usize {
    let v = 100.0 * v;
    if (v - v.round()).abs() < 1e-6 { 0 } else if (10.0 * v - (10.0 * v).round()).abs() < 1e-6 { 1 } else { 2 }
}

fn share(v: f64) -> String {
    pct(v, places(v))
}

/// A test with everything fixed except the size and the effect.
#[derive(Clone, Copy)]
struct Case {
    test: PowerTest,
    alpha: f64,
    two: bool,
    ratio: f64,
    /// Standard deviation, reference proportion or reference rate.
    base: f64,
    /// Groups of the ANOVA or predictors of the regression.
    k: usize,
}

impl Case {
    fn proportions(&self) -> bool {
        matches!(self.test, PowerTest::OneProportion | PowerTest::TwoProportions)
    }
    fn counts(&self) -> bool {
        self.proportions() || matches!(self.test, PowerTest::OneRate | PowerTest::TwoRates)
    }
    fn paired(&self) -> bool {
        matches!(self.test, PowerTest::TwoMeans | PowerTest::TwoProportions | PowerTest::TwoRates | PowerTest::TwoSigmas)
    }
    fn means(&self) -> bool {
        matches!(self.test, PowerTest::OneMean | PowerTest::TwoMeans | PowerTest::Anova)
    }
    fn fewest(&self) -> usize {
        match self.test {
            PowerTest::Correlation => 4,
            PowerTest::Regression => self.k + 2,
            _ => 2,
        }
    }
    /// Value of the effect when there is none.
    fn null(&self) -> f64 {
        match self.test {
            PowerTest::OneSigma | PowerTest::TwoSigmas => 1.0,
            _ if self.counts() => self.base,
            _ => 0.0,
        }
    }
    /// Largest value that the effect can take.
    fn limit(&self) -> f64 {
        if self.proportions() || matches!(self.test, PowerTest::Correlation | PowerTest::Regression) { 1.0 - 1e-9 } else { f64::INFINITY }
    }
    fn second(&self, n: usize) -> usize {
        if self.paired() { ((n as f64 * self.ratio - 1e-9).ceil() as usize).max(2) } else { 0 }
    }
    fn total(&self, n: usize) -> usize {
        if self.test == PowerTest::Anova { n * self.k } else { n + self.second(n) }
    }

    fn power(&self, n: usize, effect: f64) -> f64 {
        let (n1, n2) = (n as f64, self.second(n) as f64);
        let side = if self.two { self.alpha / 2.0 } else { self.alpha };
        let student = |shift: f64, df: f64| {
            let c = t_quantile(1.0 - side, df);
            1.0 - nct_cdf(c, df, shift) + if self.two { nct_cdf(-c, df, shift) } else { 0.0 }
        };
        let normal = |distance: f64, null: f64, real: f64| {
            let c = norm_quantile(1.0 - side) * null;
            norm_cdf((distance - c) / real) + if self.two { norm_cdf((-distance - c) / real) } else { 0.0 }
        };
        // Variance of one observation.
        let var = |p: f64| if self.proportions() { p * (1.0 - p) } else { p };
        // Both tails, or the one the effect points to.
        let tails = |low: f64, high: f64| if self.two { low + high } else if effect > 1.0 { high } else { low };
        let p = match self.test {
            PowerTest::OneMean => student(effect.abs() / self.base * n1.sqrt(), n1 - 1.0),
            PowerTest::TwoMeans => student(effect.abs() / self.base * (n1 * n2 / (n1 + n2)).sqrt(), n1 + n2 - 2.0),
            PowerTest::Anova => {
                let k = self.k as f64;
                let (d1, d2) = (k - 1.0, k * (n1 - 1.0));
                ncf_sf(f_critical(self.alpha, d1, d2), d1, d2, effect * effect * k * n1)
            }
            PowerTest::OneProportion | PowerTest::OneRate => normal((effect - self.base).abs(), (var(self.base) / n1).sqrt(), (var(effect) / n1).sqrt()),
            PowerTest::TwoProportions | PowerTest::TwoRates => {
                let pooled = (n1 * self.base + n2 * effect) / (n1 + n2);
                normal((effect - self.base).abs(), (var(pooled) * (1.0 / n1 + 1.0 / n2)).sqrt(), (var(self.base) / n1 + var(effect) / n2).sqrt())
            }
            PowerTest::OneSigma => {
                let (df, r) = (n1 - 1.0, effect * effect);
                tails(1.0 - chi2_sf(chi2_quantile(side, df) / r, df), chi2_sf(chi2_quantile(1.0 - side, df) / r, df))
            }
            PowerTest::TwoSigmas => {
                let (a, b, r) = (n1 - 1.0, n2 - 1.0, effect * effect);
                tails(1.0 - f_sf(f_quantile(side, a, b) / r, a, b), f_sf(f_quantile(1.0 - side, a, b) / r, a, b))
            }
            PowerTest::Correlation => {
                // Critical value of the exact test and Fisher's
                // transformation with its bias.
                let c = t_quantile(1.0 - side, n1 - 2.0);
                let c = (c / (c * c + n1 - 2.0).sqrt()).atanh();
                let (r, k) = (effect.abs(), (n1 - 3.0).sqrt());
                let z = r.atanh() + r / (2.0 * (n1 - 1.0));
                norm_cdf((z - c) * k) + if self.two { norm_cdf((-z - c) * k) } else { 0.0 }
            }
            PowerTest::Regression => {
                let (d1, d2) = (self.k as f64, n1 - self.k as f64 - 1.0);
                ncf_sf(f_critical(self.alpha, d1, d2), d1, d2, effect / (1.0 - effect) * n1)
            }
        };
        p.clamp(0.0, 1.0)
    }

    fn size(&self, target: f64, effect: f64) -> Option<usize> {
        let mut hi = self.fewest();
        let mut lo = hi;
        while self.power(hi, effect) < target {
            lo = hi + 1;
            hi *= 2;
            if hi > MOST {
                return None;
            }
        }
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.power(mid, effect) >= target { hi = mid } else { lo = mid + 1 }
        }
        Some(lo)
    }

    /// Smallest effect above (or below) the null value that reaches the power.
    fn effect(&self, n: usize, target: f64, up: bool) -> Option<f64> {
        let null = self.null();
        let (mut near, mut far) = if up {
            let mut step = if self.means() && self.test != PowerTest::Anova { self.base } else { 1.0 };
            while null + step < self.limit() && self.power(n, null + step) < target {
                step *= 2.0;
                if step > 1e12 {
                    return None;
                }
            }
            (null, (null + step).min(self.limit()))
        } else {
            (null, 1e-9 * null)
        };
        if self.power(n, far) < target {
            return None;
        }
        for _ in 0..100 {
            let mid = 0.5 * (near + far);
            if self.power(n, mid) >= target { far = mid } else { near = mid }
        }
        Some(far)
    }

    fn name(&self) -> &'static str {
        match self.test {
            PowerTest::OneMean => t!("Una media o diferencias emparejadas (t)"),
            PowerTest::TwoMeans => t!("Dos medias (t)"),
            PowerTest::Anova => t!("Varias medias (ANOVA)"),
            PowerTest::OneProportion => t!("Una proporción"),
            PowerTest::TwoProportions => t!("Dos proporciones"),
            PowerTest::OneRate => t!("Una tasa (Poisson)"),
            PowerTest::TwoRates => t!("Dos tasas (Poisson)"),
            PowerTest::OneSigma => t!("Una desviación típica"),
            PowerTest::TwoSigmas => t!("Dos desviaciones típicas"),
            PowerTest::Correlation => t!("Una correlación"),
            PowerTest::Regression => t!("Regresión lineal"),
        }
    }

    fn axis(&self) -> &'static str {
        match self.test {
            PowerTest::OneMean | PowerTest::TwoMeans => t!("Diferencia de medias"),
            PowerTest::Anova => t!("Tamaño del efecto f"),
            PowerTest::OneProportion | PowerTest::TwoProportions => t!("% que se quiere detectar"),
            PowerTest::OneRate | PowerTest::TwoRates => t!("Tasa que se quiere detectar"),
            PowerTest::OneSigma | PowerTest::TwoSigmas => t!("Razón de desviaciones típicas"),
            PowerTest::Correlation => t!("Correlación"),
            PowerTest::Regression => "R²",
        }
    }

    /// Distance between the largest and the smallest mean when the others are
    /// halfway: the hardest case for a given distance.
    fn range(&self, f: f64) -> f64 {
        f * self.base * (2.0 * self.k as f64).sqrt()
    }

    fn describe(&self, effect: f64, proposed: bool) -> String {
        match self.test {
            PowerTest::OneMean => tf!("una diferencia de {} con el valor de referencia", auto(effect.abs())),
            PowerTest::TwoMeans => tf!("una diferencia de {} entre las dos medias", auto(effect.abs())),
            PowerTest::Anova if proposed => t!("las diferencias entre las medias propuestas").into(),
            PowerTest::Anova => tf!("una diferencia de {} entre la media mayor y la menor", auto(self.range(effect))),
            PowerTest::OneProportion | PowerTest::TwoProportions => tf!("la diferencia entre el {} y el {}", share(self.base), share(effect)),
            PowerTest::OneRate | PowerTest::TwoRates => tf!("la diferencia entre una tasa de {} y otra de {}", auto(self.base), auto(effect)),
            PowerTest::OneSigma => tf!("una desviación típica {} veces la de referencia", num(effect, 3)),
            PowerTest::TwoSigmas => tf!("que una desviación típica sea {} veces la otra", num(effect, 3)),
            PowerTest::Correlation => tf!("una correlación de {}", num(effect, 3)),
            PowerTest::Regression => tf!("un modelo con un R² de {}", num(effect, 3)),
        }
    }

    /// Conventional measure of the effect and its three usual thresholds.
    fn measure(&self, effect: f64) -> Option<(&'static str, f64, [f64; 3])> {
        const D: [f64; 3] = [0.2, 0.5, 0.8];
        match self.test {
            PowerTest::OneMean | PowerTest::TwoMeans => Some(("d", effect.abs() / self.base, D)),
            PowerTest::Anova => Some(("f", effect, [0.1, 0.25, 0.4])),
            PowerTest::OneProportion | PowerTest::TwoProportions => Some(("h", (2.0 * effect.sqrt().asin() - 2.0 * self.base.sqrt().asin()).abs(), D)),
            PowerTest::Correlation => Some(("r", effect.abs(), [0.1, 0.3, 0.5])),
            PowerTest::Regression => Some(("f²", effect / (1.0 - effect), [0.02, 0.15, 0.35])),
            _ => None,
        }
    }

    fn sample(&self, n: usize) -> String {
        let total = self.total(n);
        if self.test == PowerTest::Anova {
            tf!("{} observaciones en cada uno de los {} grupos ({} en total)", n, self.k, total)
        } else if !self.paired() {
            tf!("{} observaciones", n)
        } else if self.second(n) == n {
            tf!("{} observaciones en cada grupo ({} en total)", n, total)
        } else {
            tf!("{} observaciones en el primer grupo y {} en el segundo ({} en total)", n, self.second(n), total)
        }
    }
}

fn spread(table: Option<&Table>, column: Option<&String>, sd: Option<f64>) -> Result<(f64, bool)> {
    if let Some(name) = column {
        let table = table.ok_or_else(|| StatError::invalid(t!("Este análisis necesita una tabla de datos.")))?;
        let v = table.numeric_clean(name)?;
        if v.len() < 3 {
            return Err(StatError::insufficient(name, 3, v.len()));
        }
        let s = crate::descriptive::std_dev(&v);
        if !(s > 0.0) {
            return Err(StatError::invalid(tf!("Todos los valores de «{}» son iguales.", name)));
        }
        return Ok((s, true));
    }
    let s = sd.unwrap_or(1.0);
    if !(s.is_finite() && s > 0.0) {
        return Err(StatError::invalid(t!("La desviación típica debe ser positiva.")));
    }
    Ok((s, false))
}

fn check_range(p: &PowerParams) -> Result<()> {
    if !(0.5..=0.9999).contains(&p.confidence) {
        return Err(StatError::invalid(t!("El nivel de confianza debe estar entre 50 % y 99,99 %.")));
    }
    if p.solve != Solve::Power && !(p.power > 1.0 - p.confidence && p.power <= 0.9999) {
        return Err(StatError::invalid(t!("La potencia debe ser mayor que el riesgo α y menor que 100 %.")));
    }
    if !(0.01..=100.0).contains(&p.ratio) {
        return Err(StatError::invalid(t!("La razón entre los tamaños de los grupos debe estar entre 0,01 y 100.")));
    }
    Ok(())
}

pub fn power(table: Option<&Table>, p: &PowerParams) -> Result<AnalysisResult> {
    check_range(p)?;
    let mut case = Case { test: p.test, alpha: 1.0 - p.confidence, two: !p.one_sided, ratio: p.ratio, base: 1.0, k: 1 };
    let mut from_data = false;
    if case.means() {
        (case.base, from_data) = spread(table, p.column.as_ref(), p.sd)?;
    } else if case.counts() {
        case.base = p.reference;
        let ok = |v: f64| v.is_finite() && v > 0.0 && (!case.proportions() || v < 1.0);
        if !ok(p.reference) || (p.solve != Solve::Effect && !ok(p.expected)) {
            return Err(StatError::invalid(if case.proportions() { t!("Las proporciones deben estar entre 0 y 1, sin llegar a los extremos.") } else { t!("Las tasas deben ser positivas.") }));
        }
    }
    let known = p.solve != Solve::Effect;
    let mut effect = match p.test {
        PowerTest::OneMean | PowerTest::TwoMeans => p.difference.abs(),
        PowerTest::Anova => {
            case.k = if known { p.means.len() } else { p.groups };
            if !(2..=100).contains(&case.k) || p.means.iter().any(|m| !m.is_finite()) {
                return Err(StatError::invalid(t!("El ANOVA necesita las medias de 2 grupos o más.")));
            }
            let center = p.means.iter().sum::<f64>() / p.means.len().max(1) as f64;
            (p.means.iter().map(|m| (m - center).powi(2)).sum::<f64>() / p.means.len().max(1) as f64).sqrt() / case.base
        }
        PowerTest::OneSigma | PowerTest::TwoSigmas => p.sigma_ratio,
        PowerTest::Correlation => p.correlation.abs(),
        PowerTest::Regression => {
            case.k = p.predictors;
            if !(1..=1000).contains(&case.k) {
                return Err(StatError::invalid(t!("La regresión necesita entre 1 y 1000 regresores.")));
            }
            p.r2
        }
        _ => p.expected,
    };
    if known {
        let inside = effect.is_finite() && effect > 0.0 && effect <= case.limit();
        if !inside || (effect - case.null()).abs() < 1e-9 * (1.0 + case.null().abs()) {
            return Err(StatError::invalid(match p.test {
                PowerTest::Correlation | PowerTest::Regression => t!("El efecto debe ser mayor que 0 y menor que 1."),
                _ => t!("El efecto que se quiere detectar es nulo: indica una diferencia con la referencia."),
            }));
        }
    }
    let n = if p.solve == Solve::Size {
        case.size(p.power, effect).ok_or_else(|| StatError::invalid(t!("Harían falta más de 10 millones de observaciones: el efecto es demasiado pequeño.")))?
    } else {
        let n = p.n.unwrap_or(30);
        if !(case.fewest()..=MOST).contains(&n) {
            return Err(StatError::invalid(tf!("El tamaño de la muestra debe estar entre {} y {}.", case.fewest(), MOST)));
        }
        n
    };
    let mut down = None;
    if !known {
        if case.counts() || matches!(p.test, PowerTest::OneSigma | PowerTest::TwoSigmas) {
            down = case.effect(n, p.power, false);
        }
        effect = case.effect(n, p.power, true).or(down).ok_or_else(|| StatError::invalid(t!("Con tan pocas observaciones ningún efecto alcanza esa potencia.")))?;
        if down.is_some_and(|d| (d - effect).abs() < 1e-12) {
            down = None;
        }
    }
    let reached = case.power(n, effect);

    let mut out = AnalysisResult::new(Module::Stats, match p.solve {
        Solve::Size => t!("Tamaño de muestra"),
        Solve::Power => t!("Potencia del contraste"),
        Solve::Effect => t!("Efecto mínimo detectable"),
    });
    let sided = !matches!(p.test, PowerTest::Anova | PowerTest::Regression);
    out.subtitle = format!("{} · α = {}{}", case.name(), share(case.alpha), if !sided { String::new() } else if case.two { format!(" · {}", t!("dos lados")) } else { format!(" · {}", t!("un lado")) });
    let grouped = case.paired() || p.test == PowerTest::Anova;
    if grouped && (!case.paired() || case.second(n) == n) {
        out.metrics.push(Metric::new("n", t!("Tamaño de cada grupo"), n).format(Nf::Integer));
    } else if grouped {
        out.metrics.push(Metric::new("n", t!("Tamaño del primer grupo"), n).format(Nf::Integer));
        out.metrics.push(Metric::new("n2", t!("Tamaño del segundo grupo"), case.second(n)).format(Nf::Integer));
    }
    out.metrics.push(Metric::new("total", if grouped { t!("Total") } else { t!("Tamaño de muestra") }, case.total(n)).format(Nf::Integer));
    let enough = reached >= if known && p.solve == Solve::Power { 0.8 } else { p.power - 1e-9 };
    out.metrics.push(Metric::new("power", t!("Potencia"), reached).format(Nf::Percent).tone(if enough { Status::Ok } else { Status::Warn }));
    if p.solve == Solve::Effect {
        let format = if case.proportions() { Nf::Percent } else { Nf::Auto };
        let label = if p.test == PowerTest::Anova { t!("Diferencia entre la media mayor y la menor") } else if case.proportions() { t!("Proporción detectable") } else { case.axis() };
        out.metrics.push(Metric::new("effect", label, if p.test == PowerTest::Anova { case.range(effect) } else { effect }).format(format));
        if let Some(d) = down {
            out.metrics.push(Metric::new("effect_below", t!("Hacia abajo"), d).format(format));
        }
    }
    let measure = case.measure(effect);
    if let Some((symbol, value, _)) = measure {
        out.metrics.push(Metric::new("size", &tf!("Tamaño del efecto ({})", symbol), value));
    }

    let what = case.describe(effect, known);
    out.interpretation.push(match p.solve {
        Solve::Size => tf!("Para detectar {} con una potencia del {} hacen falta {}.", what, share(p.power), case.sample(n)),
        Solve::Power => tf!("Con {}, la probabilidad de detectar {} es del {}.", case.sample(n), what, pct(reached, 1)),
        Solve::Effect => tf!("Con {}, el menor efecto que se detecta con una potencia del {} es {}.", case.sample(n), share(p.power), what),
    });
    if let Some(d) = down {
        out.interpretation.push(tf!("En el otro sentido, se detecta {}.", case.describe(d, false)));
    }
    if p.solve == Solve::Power && reached < 0.8 {
        if let Some(more) = case.size(0.8, effect) {
            out.interpretation.push(tf!("Es fácil no ver un efecto que existe: para llegar al 80 % harían falta {}.", case.sample(more)));
        }
    }
    if let Some((symbol, value, [small, medium, large])) = measure {
        let how = if value < small { t!("muy pequeño") } else if value < medium { t!("pequeño") } else if value < large { t!("mediano") } else { t!("grande") };
        out.interpretation.push(tf!("Según las referencias habituales, es un efecto {} ({} = {}).", how, symbol, num(value, 2)));
    }
    let null = case.null();
    let at = |part: f64| null + part * (effect - null);
    if known {
        if let Some(more) = case.size(if p.solve == Solve::Size { p.power } else { 0.8 }, at(0.5)) {
            out.interpretation.push(tf!("Un efecto la mitad de grande exigiría {}.", case.sample(more)));
        }
    }
    if case.means() {
        // The same differences with a larger spread.
        let worse = Case { base: case.base * 1.2, ..case };
        let e = if p.test == PowerTest::Anova { effect / 1.2 } else { effect };
        out.interpretation.push(tf!("Si la desviación típica real fuera un 20 % mayor, la potencia bajaría al {}.", pct(worse.power(n, e), 1)));
        out.assumptions.push(if from_data {
            note("spread", t!("Desviación típica"), Status::Ok, tf!("Se usa la de la columna: {}. Si mezcla grupos con medias distintas, exagera la variación de cada grupo.", auto(case.base)))
        } else {
            note("spread", t!("Desviación típica"), Status::Ok, tf!("Se supone {} en cada grupo: conviene que salga de un estudio anterior.", auto(case.base)))
        });
        out.assumptions.push(if n >= 30 {
            note("normality", t!("Normalidad"), Status::Ok, t!("Con 30 observaciones o más por grupo, la potencia apenas depende de que los datos sean normales.").into())
        } else {
            note("normality", t!("Normalidad"), Status::Warn, t!("Con menos de 30 observaciones por grupo el cálculo necesita datos aproximadamente normales.").into())
        });
    } else if matches!(p.test, PowerTest::OneSigma | PowerTest::TwoSigmas) {
        out.assumptions.push(note("normality", t!("Normalidad"), Status::Warn, t!("Los contrastes de desviaciones típicas son muy sensibles a la falta de normalidad, con cualquier tamaño de muestra.").into()));
    } else if case.counts() {
        let n2 = if case.paired() { case.second(n) } else { n } as f64;
        let least = [(n as f64, case.base), (n2, effect)].iter().map(|(n, p)| n * if case.proportions() { p.min(1.0 - p) } else { *p }).fold(f64::INFINITY, f64::min);
        out.assumptions.push(if least >= 5.0 {
            note("expected_counts", t!("Tamaño para la aproximación normal"), Status::Ok, tf!("El menor recuento esperado es {}: la aproximación normal es buena.", num(least, 1)))
        } else {
            note("expected_counts", t!("Tamaño para la aproximación normal"), Status::Warn, tf!("El menor recuento esperado es {}, por debajo de 5: el resultado es solo orientativo.", num(least, 1)))
        });
        if p.test == PowerTest::OneProportion {
            let exact = exact_binomial(n, case.base, effect, case.alpha, case.two);
            let text = tf!("El contraste binomial exacto tiene una potencia del {} con esa muestra.", pct(exact, 1));
            out.assumptions.push(note("exact", t!("Contraste exacto"), if exact >= reached - 0.03 { Status::Ok } else { Status::Warn }, text));
        }
    } else {
        out.assumptions.push(note("normality", t!("Normalidad"), Status::Ok, t!("Se supone una relación lineal con errores normales.").into()));
    }

    // Power against the size.
    let last = case.size(0.99, effect).unwrap_or(n).max(n + n / 5).min(6 * n + 10).max(case.fewest() + 4);
    let step = ((last - case.fewest()) / 150).max(1);
    let sizes: Vec<usize> = (case.fewest()..=last).step_by(step).collect();
    let x: Vec<f64> = sizes.iter().map(|n| *n as f64).collect();
    let y: Vec<f64> = sizes.iter().map(|n| 100.0 * case.power(*n, effect)).collect();
    let goal = if p.solve == Solve::Power { 0.8 } else { p.power };
    let here = |x: f64| vec![PointSet::new(t!("Este estudio"), &[x], &[100.0 * reached])];
    let mark = || vec![Marker::y(100.0 * goal, share(goal))];
    out.charts.push(Chart::new("size", t!("Potencia según el tamaño de la muestra"), ChartData::Line { series: vec![LineSeries::new(t!("Potencia"), &x, &y)], bands: vec![], points: here(n as f64), markers: mark(), x_axis: Default::default() }).labels(if grouped { t!("Observaciones del primer grupo") } else { t!("Observaciones") }, t!("Potencia (%)")));
    // Power against the effect with this sample, half and double.
    let scale = if case.proportions() { 100.0 } else { 1.0 };
    let far = if effect > null { at(2.0).min(if case.limit() < 1.0 { 0.999 } else { f64::INFINITY }) } else { at(2.0).max(0.001 * null) };
    let grid: Vec<f64> = (0..=100).map(|i| null + (far - null) * f64::from(i) / 100.0).collect();
    let shown: Vec<f64> = grid.iter().map(|e| e * scale).collect();
    let mut around = vec![n];
    around.extend([(n / 2).max(case.fewest()), 2 * n].iter().filter(|m| **m != n));
    let series = around.iter().map(|m| LineSeries::new(&tf!("n = {}", m), &shown, &grid.iter().map(|e| 100.0 * case.power(*m, *e)).collect::<Vec<_>>())).collect();
    out.charts.push(Chart::new("effect", t!("Potencia según el efecto"), ChartData::Line { series, bands: vec![], points: here(effect * scale), markers: mark(), x_axis: Default::default() }).labels(case.axis(), t!("Potencia (%)")));

    let format = if case.proportions() { Nf::Percent } else { Nf::Auto };
    let mut table = ResultTable::new("sizes", if grouped { t!("Observaciones del primer grupo según el efecto y la potencia") } else { t!("Observaciones según el efecto y la potencia") }, &[(case.axis(), format), (t!("Potencia 80 %"), Nf::Integer), (t!("Potencia 90 %"), Nf::Integer), (t!("Potencia 95 %"), Nf::Integer), (t!("Potencia 99 %"), Nf::Integer)]);
    for part in [0.5, 0.75, 1.0, 1.25, 1.5] {
        let e = at(part);
        if e <= 0.0 || e >= case.limit() {
            continue;
        }
        let mut row: Vec<Cell> = vec![e.into()];
        row.extend([0.8, 0.9, 0.95, 0.99].iter().map(|g| case.size(*g, e).map_or(Cell::Null, |n| n.into())));
        table.push(row);
    }
    out.tables.push(table);
    let mut table = ResultTable::new("powers", t!("Potencia con otras muestras"), &[(if grouped { t!("Observaciones del primer grupo") } else { t!("Observaciones") }, Nf::Integer), (t!("Total"), Nf::Integer), (t!("Potencia"), Nf::Percent)]);
    let mut others: Vec<usize> = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0].iter().map(|f| ((f * n as f64).round() as usize).max(case.fewest())).collect();
    others.dedup();
    for m in others {
        table.push(vec![m.into(), case.total(m).into(), case.power(m, effect).into()]);
    }
    out.tables.push(table);
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Estimate {
    #[default]
    Mean,
    Proportion,
}

fn margin() -> f64 {
    0.05
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PrecisionParams {
    #[serde(default)]
    pub estimate: Estimate,
    /// Margen de error deseado: mitad del intervalo de confianza.
    #[serde(default = "margin")]
    pub margin: f64,
    /// Tamaño de la muestra; si se indica, se calcula su margen de error.
    #[serde(default)]
    pub n: Option<usize>,
    #[serde(default)]
    pub sd: Option<f64>,
    /// Columna de la que se toma la desviación típica.
    #[serde(default)]
    pub column: Option<String>,
    /// Proporción prevista; 0,5 es el caso más desfavorable.
    #[serde(default = "half")]
    pub proportion: f64,
    /// Tamaño de la población; vacío si es muy grande.
    #[serde(default)]
    pub population: Option<usize>,
    #[serde(default = "confidence")]
    pub confidence: f64,
}

pub fn precision(table: Option<&Table>, p: &PrecisionParams) -> Result<AnalysisResult> {
    if !(0.5..=0.9999).contains(&p.confidence) {
        return Err(StatError::invalid(t!("El nivel de confianza debe estar entre 50 % y 99,99 %.")));
    }
    let binary = p.estimate == Estimate::Proportion;
    let (sd, from_data) = if binary {
        if !(p.proportion > 0.0 && p.proportion < 1.0) {
            return Err(StatError::invalid(t!("Las proporciones deben estar entre 0 y 1, sin llegar a los extremos.")));
        }
        ((p.proportion * (1.0 - p.proportion)).sqrt(), false)
    } else {
        spread(table, p.column.as_ref(), p.sd)?
    };
    if p.population.is_some_and(|m| m < 3) {
        return Err(StatError::invalid(t!("La población debe tener al menos 3 elementos.")));
    }
    let most = p.population.unwrap_or(MOST);
    // Half width of the interval, with the correction for a finite population.
    let width = |n: usize, confidence: f64| {
        let (nf, side) = (n as f64, 0.5 + confidence / 2.0);
        let q = if binary { norm_quantile(side) } else { t_quantile(side, nf - 1.0) };
        let rest = p.population.map_or(1.0, |m| ((m as f64 - nf) / (m as f64 - 1.0)).max(0.0));
        q * sd * (rest / nf).sqrt()
    };
    let fewest = if binary { 1 } else { 2 };
    let size = |margin: f64, confidence: f64| {
        let (mut lo, mut hi) = (fewest, most);
        if width(hi, confidence) > margin {
            return None;
        }
        while lo < hi {
            let mid = (lo + hi) / 2;
            if width(mid, confidence) <= margin * (1.0 + 1e-12) { hi = mid } else { lo = mid + 1 }
        }
        Some(lo)
    };
    let n = match p.n {
        Some(n) if (2..=most).contains(&n) => n,
        Some(_) => return Err(StatError::invalid(tf!("El tamaño de la muestra debe estar entre {} y {}.", 2, most))),
        None if !(p.margin.is_finite() && p.margin > 0.0 && (!binary || p.margin < 1.0)) => return Err(StatError::invalid(if binary { t!("El margen de error de una proporción debe estar entre 0 y 1.") } else { t!("El margen de error debe ser positivo.") })),
        None => size(p.margin, p.confidence).ok_or_else(|| StatError::invalid(t!("Harían falta más de 10 millones de observaciones: admite un margen mayor.")))?,
    };
    let reached = width(n, p.confidence);
    let (format, scale) = if binary { (Nf::Percent, 100.0) } else { (Nf::Auto, 1.0) };
    let level = share(p.confidence);
    let show = |v: f64| if binary { tf!("{} puntos", num(100.0 * v, places(v))) } else { auto(v) };
    let mut out = AnalysisResult::new(Module::Stats, if p.n.is_some() { t!("Margen de error de una muestra") } else { t!("Tamaño de muestra para un margen de error") });
    out.subtitle = format!("{} · {}", if binary { t!("Proporción") } else { t!("Media") }, level);
    out.metrics = vec![Metric::new("n", t!("Tamaño de muestra"), n).format(Nf::Integer), Metric::new("margin", t!("Margen de error"), reached).format(format)];
    if let Some(m) = p.population {
        out.metrics.push(Metric::new("share", t!("Parte de la población"), n as f64 / m as f64).format(Nf::Percent));
    }
    out.interpretation.push(if p.n.is_some() { tf!("Con {} observaciones, el intervalo al {} llega {} a cada lado de la estimación.", n, level, show(reached)) } else { tf!("Con {} observaciones, el intervalo al {} no se separa más de {} de la estimación.", n, level, show(p.margin)) });
    if let Some(more) = size(reached / 2.0, p.confidence) {
        out.interpretation.push(tf!("Reducir el margen a la mitad exige {} observaciones.", more));
    }
    if binary {
        let worst = 0.5 * reached / sd;
        if (p.proportion - 0.5).abs() > 1e-9 {
            out.interpretation.push(tf!("Si la proporción real estuviera cerca del 50 %, el margen llegaría a {}.", show(worst)));
        }
        let least = n as f64 * p.proportion.min(1.0 - p.proportion);
        out.assumptions.push(if least >= 5.0 {
            note("expected_counts", t!("Tamaño para la aproximación normal"), Status::Ok, tf!("El menor recuento esperado es {}: la aproximación normal es buena.", num(least, 1)))
        } else {
            note("expected_counts", t!("Tamaño para la aproximación normal"), Status::Warn, tf!("El menor recuento esperado es {}, por debajo de 5: el resultado es solo orientativo.", num(least, 1)))
        });
    } else {
        out.assumptions.push(if from_data { note("spread", t!("Desviación típica"), Status::Ok, tf!("Se usa la de la columna: {}.", auto(sd))) } else { note("spread", t!("Desviación típica"), Status::Ok, tf!("Se supone {}: conviene que salga de un estudio anterior.", auto(sd))) });
        out.assumptions.push(if n >= 30 {
            note("normality", t!("Normalidad"), Status::Ok, t!("Con 30 observaciones o más, el intervalo de la media apenas depende de que los datos sean normales.").into())
        } else {
            note("normality", t!("Normalidad"), Status::Warn, t!("Con menos de 30 observaciones el cálculo necesita datos aproximadamente normales.").into())
        });
    }
    out.assumptions.push(note("random", t!("Muestra al azar"), Status::Ok, t!("El margen solo cuenta el error del azar: una muestra mal elegida se equivoca aunque sea grande.").into()));

    let last = (3 * n).clamp(20, most.max(20)).min(most);
    let first = if binary { (n / 10).max(fewest) } else { (n / 10).max(3) }.min(last);
    let step = ((last - first) / 150).max(1);
    let sizes: Vec<usize> = (first..=last).step_by(step).collect();
    let x: Vec<f64> = sizes.iter().map(|n| *n as f64).collect();
    let series = [0.9, 0.95, 0.99].iter().map(|c| LineSeries::new(&tf!("Confianza {}", pct(*c, 0)), &x, &sizes.iter().map(|n| scale * width(*n, *c)).collect::<Vec<_>>())).collect();
    let y_label = if binary { t!("Margen de error (puntos)") } else { t!("Margen de error") };
    out.charts.push(Chart::new("margin", t!("Margen de error según el tamaño de la muestra"), ChartData::Line { series, bands: vec![], points: vec![PointSet::new(t!("Este estudio"), &[n as f64], &[scale * reached])], markers: vec![], x_axis: Default::default() }).labels(t!("Observaciones"), y_label));
    let mut table = ResultTable::new("sizes", t!("Observaciones según el margen y la confianza"), &[(t!("Margen de error"), format), (t!("Confianza 90 %"), Nf::Integer), (t!("Confianza 95 %"), Nf::Integer), (t!("Confianza 99 %"), Nf::Integer)]);
    for f in [0.25, 0.5, 0.75, 1.0, 1.5, 2.0] {
        let m = f * if p.n.is_some() { reached } else { p.margin };
        if m <= 0.0 {
            continue;
        }
        let mut row: Vec<Cell> = vec![m.into()];
        row.extend([0.9, 0.95, 0.99].iter().map(|c| size(m, *c).map_or(Cell::Null, |n| n.into())));
        table.push(row);
    }
    out.tables.push(table);
    Ok(out)
}
