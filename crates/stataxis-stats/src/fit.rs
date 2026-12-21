//! Maximum likelihood fitting of continuous distributions.

use crate::descriptive::{mean, sorted, variance};
use crate::dist::{kolmogorov_sf, norm_cdf, norm_quantile};
use stataxis_core::{Result, StatError};
use statrs::distribution::{Beta, ContinuousCDF, Gamma};
use statrs::function::beta::{beta_reg, ln_beta};
use statrs::function::gamma::{digamma, gamma_lr, ln_gamma};

/// Continuous distribution with its parameters.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(tag = "family", rename_all = "snake_case")]
pub enum Distribution {
    Normal { mean: f64, std: f64 },
    /// Parameters of the logarithm.
    Lognormal { mu: f64, sigma: f64 },
    Gamma { shape: f64, scale: f64 },
    /// Beta scaled to `[min, max]`.
    Beta { alpha: f64, beta: f64, min: f64, max: f64 },
    Weibull { shape: f64, scale: f64 },
    Exponential { rate: f64 },
    Uniform { min: f64, max: f64 },
    Triangular { min: f64, mode: f64, max: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    Normal,
    Lognormal,
    Gamma,
    Beta,
    Weibull,
    Exponential,
    Uniform,
    Triangular,
}

impl Family {
    pub const ALL: [Self; 8] = [
        Self::Normal,
        Self::Lognormal,
        Self::Gamma,
        Self::Beta,
        Self::Weibull,
        Self::Exponential,
        Self::Uniform,
        Self::Triangular,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Lognormal => "Lognormal",
            Self::Gamma => "Gamma",
            Self::Beta => "Beta escalada",
            Self::Weibull => "Weibull",
            Self::Exponential => "Exponencial",
            Self::Uniform => "Uniforme",
            Self::Triangular => "Triangular",
        }
    }

    fn parameters(self) -> usize {
        match self {
            Self::Exponential => 1,
            Self::Normal | Self::Lognormal | Self::Gamma | Self::Weibull | Self::Uniform => 2,
            Self::Triangular => 3,
            Self::Beta => 4,
        }
    }
}

impl Distribution {
    pub fn family(&self) -> Family {
        match self {
            Self::Normal { .. } => Family::Normal,
            Self::Lognormal { .. } => Family::Lognormal,
            Self::Gamma { .. } => Family::Gamma,
            Self::Beta { .. } => Family::Beta,
            Self::Weibull { .. } => Family::Weibull,
            Self::Exponential { .. } => Family::Exponential,
            Self::Uniform { .. } => Family::Uniform,
            Self::Triangular { .. } => Family::Triangular,
        }
    }

    pub fn validate(&self) -> Result<()> {
        let ok = match *self {
            Self::Normal { mean, std } => mean.is_finite() && std > 0.0,
            Self::Lognormal { mu, sigma } => mu.is_finite() && sigma > 0.0,
            Self::Gamma { shape, scale } | Self::Weibull { shape, scale } => shape > 0.0 && scale > 0.0,
            Self::Beta { alpha, beta, min, max } => alpha > 0.0 && beta > 0.0 && min < max,
            Self::Exponential { rate } => rate > 0.0,
            Self::Uniform { min, max } => min < max,
            Self::Triangular { min, mode, max } => min < max && min <= mode && mode <= max,
        };
        if ok && self.parameters().iter().all(|p| p.1.is_finite()) {
            Ok(())
        } else {
            Err(StatError::invalid(format!(
                "Parámetros no válidos para la distribución {}: {}.",
                self.family().label(),
                self.describe()
            )))
        }
    }

    pub fn parameters(&self) -> Vec<(&'static str, f64)> {
        match *self {
            Self::Normal { mean, std } => vec![("μ", mean), ("σ", std)],
            Self::Lognormal { mu, sigma } => vec![("μ log", mu), ("σ log", sigma)],
            Self::Gamma { shape, scale } | Self::Weibull { shape, scale } => {
                vec![("forma", shape), ("escala", scale)]
            }
            Self::Beta { alpha, beta, min, max } => {
                vec![("α", alpha), ("β", beta), ("mín", min), ("máx", max)]
            }
            Self::Exponential { rate } => vec![("λ", rate)],
            Self::Uniform { min, max } => vec![("mín", min), ("máx", max)],
            Self::Triangular { min, mode, max } => vec![("mín", min), ("moda", mode), ("máx", max)],
        }
    }

    pub fn describe(&self) -> String {
        self.parameters()
            .iter()
            .map(|(n, v)| format!("{n} = {}", stataxis_core::format::auto(*v)))
            .collect::<Vec<_>>()
            .join("; ")
    }

    pub fn ln_pdf(&self, x: f64) -> f64 {
        const NEG: f64 = f64::NEG_INFINITY;
        let half_ln_2pi = 0.5 * (2.0 * std::f64::consts::PI).ln();
        match *self {
            Self::Normal { mean, std } => -0.5 * ((x - mean) / std).powi(2) - std.ln() - half_ln_2pi,
            Self::Lognormal { mu, sigma } => {
                if x <= 0.0 {
                    return NEG;
                }
                -0.5 * ((x.ln() - mu) / sigma).powi(2) - sigma.ln() - half_ln_2pi - x.ln()
            }
            Self::Gamma { shape, scale } => {
                if x <= 0.0 {
                    return NEG;
                }
                (shape - 1.0) * x.ln() - x / scale - shape * scale.ln() - ln_gamma(shape)
            }
            Self::Beta { alpha, beta, min, max } => {
                let u = (x - min) / (max - min);
                if u <= 0.0 || u >= 1.0 {
                    return NEG;
                }
                (alpha - 1.0) * u.ln() + (beta - 1.0) * (-u).ln_1p() - ln_beta(alpha, beta) - (max - min).ln()
            }
            Self::Weibull { shape, scale } => {
                if x <= 0.0 {
                    return NEG;
                }
                let z = x / scale;
                (shape / scale).ln() + (shape - 1.0) * z.ln() - z.powf(shape)
            }
            Self::Exponential { rate } => {
                if x < 0.0 {
                    NEG
                } else {
                    rate.ln() - rate * x
                }
            }
            Self::Uniform { min, max } => {
                if x < min || x > max {
                    NEG
                } else {
                    -(max - min).ln()
                }
            }
            Self::Triangular { min, mode, max } => {
                let d = if x < min || x > max {
                    0.0
                } else if x < mode {
                    2.0 * (x - min) / ((max - min) * (mode - min))
                } else if x > mode {
                    2.0 * (max - x) / ((max - min) * (max - mode))
                } else {
                    2.0 / (max - min)
                };
                d.ln()
            }
        }
    }

    pub fn pdf(&self, x: f64) -> f64 {
        self.ln_pdf(x).exp()
    }

    pub fn cdf(&self, x: f64) -> f64 {
        match *self {
            Self::Normal { mean, std } => norm_cdf((x - mean) / std),
            Self::Lognormal { mu, sigma } => {
                if x <= 0.0 {
                    0.0
                } else {
                    norm_cdf((x.ln() - mu) / sigma)
                }
            }
            Self::Gamma { shape, scale } => {
                if x <= 0.0 {
                    0.0
                } else {
                    gamma_lr(shape, x / scale)
                }
            }
            Self::Beta { alpha, beta, min, max } => {
                beta_reg(alpha, beta, ((x - min) / (max - min)).clamp(0.0, 1.0))
            }
            Self::Weibull { shape, scale } => {
                if x <= 0.0 {
                    0.0
                } else {
                    -(-(x / scale).powf(shape)).exp_m1()
                }
            }
            Self::Exponential { rate } => {
                if x <= 0.0 {
                    0.0
                } else {
                    -(-rate * x).exp_m1()
                }
            }
            Self::Uniform { min, max } => ((x - min) / (max - min)).clamp(0.0, 1.0),
            Self::Triangular { min, mode, max } => {
                if x <= min {
                    0.0
                } else if x >= max {
                    1.0
                } else if x <= mode {
                    (x - min).powi(2) / ((max - min) * (mode - min))
                } else {
                    1.0 - (max - x).powi(2) / ((max - min) * (max - mode))
                }
            }
        }
    }

    pub fn quantile(&self, p: f64) -> f64 {
        match *self {
            Self::Normal { mean, std } => mean + std * norm_quantile(p),
            Self::Lognormal { mu, sigma } => (mu + sigma * norm_quantile(p)).exp(),
            Self::Gamma { shape, scale } => {
                Gamma::new(shape, 1.0).map_or(f64::NAN, |g| g.inverse_cdf(p) * scale)
            }
            Self::Beta { alpha, beta, min, max } => {
                Beta::new(alpha, beta).map_or(f64::NAN, |b| min + (max - min) * b.inverse_cdf(p))
            }
            Self::Weibull { shape, scale } => scale * (-(-p).ln_1p()).powf(1.0 / shape),
            Self::Exponential { rate } => -(-p).ln_1p() / rate,
            Self::Uniform { min, max } => min + p * (max - min),
            Self::Triangular { min, mode, max } => {
                let c = (mode - min) / (max - min);
                if p <= c {
                    min + (p * (max - min) * (mode - min)).sqrt()
                } else {
                    max - ((1.0 - p) * (max - min) * (max - mode)).sqrt()
                }
            }
        }
    }

    pub fn mean(&self) -> f64 {
        match *self {
            Self::Normal { mean, .. } => mean,
            Self::Lognormal { mu, sigma } => (mu + sigma * sigma / 2.0).exp(),
            Self::Gamma { shape, scale } => shape * scale,
            Self::Beta { alpha, beta, min, max } => min + (max - min) * alpha / (alpha + beta),
            Self::Weibull { shape, scale } => scale * ln_gamma(1.0 + 1.0 / shape).exp(),
            Self::Exponential { rate } => 1.0 / rate,
            Self::Uniform { min, max } => (min + max) / 2.0,
            Self::Triangular { min, mode, max } => (min + mode + max) / 3.0,
        }
    }
}

pub fn trigamma(mut x: f64) -> f64 {
    let mut acc = 0.0;
    while x < 8.0 {
        acc += 1.0 / (x * x);
        x += 1.0;
    }
    let i = 1.0 / x;
    let i2 = i * i;
    acc + i + i2 / 2.0 + i2 * i * (1.0 / 6.0 - i2 * (1.0 / 30.0 - i2 * (1.0 / 42.0 - i2 / 30.0)))
}

/// Maximum likelihood estimate of one family.
pub fn fit_family(values: &[f64], family: Family) -> Result<Distribution> {
    let n = values.len();
    if n < 8 {
        return Err(StatError::insufficient("el ajuste de distribuciones", 8, n));
    }
    let nf = n as f64;
    let (min, max) = values
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
    if min == max {
        return Err(StatError::invalid("La columna es constante: no hay distribución que ajustar."));
    }
    let positive = || {
        if min > 0.0 {
            Ok(())
        } else {
            Err(StatError::invalid(format!(
                "La distribución {} exige valores estrictamente positivos.",
                family.label()
            )))
        }
    };
    let m = mean(values);
    let dist = match family {
        Family::Normal => Distribution::Normal {
            mean: m,
            std: (variance(values) * (nf - 1.0) / nf).sqrt(),
        },
        Family::Lognormal => {
            positive()?;
            let l: Vec<f64> = values.iter().map(|v| v.ln()).collect();
            Distribution::Lognormal {
                mu: mean(&l),
                sigma: (variance(&l) * (nf - 1.0) / nf).sqrt(),
            }
        }
        Family::Exponential => {
            if min < 0.0 {
                return Err(StatError::invalid("La distribución Exponencial exige valores no negativos."));
            }
            Distribution::Exponential { rate: 1.0 / m }
        }
        Family::Uniform => Distribution::Uniform { min, max },
        Family::Gamma => {
            positive()?;
            let s = m.ln() - values.iter().map(|v| v.ln()).sum::<f64>() / nf;
            let mut k = (3.0 - s + ((s - 3.0).powi(2) + 24.0 * s).sqrt()) / (12.0 * s);
            for _ in 0..100 {
                let step = (k.ln() - digamma(k) - s) / (1.0 / k - trigamma(k));
                let next = if k - step > 0.0 { k - step } else { k / 2.0 };
                let done = (next - k).abs() < 1e-12 * k;
                k = next;
                if done {
                    break;
                }
            }
            Distribution::Gamma { shape: k, scale: m / k }
        }
        Family::Weibull => {
            positive()?;
            // Scaling by the maximum keeps the powers inside (0, 1].
            let l: Vec<f64> = values.iter().map(|v| (v / max).ln()).collect();
            let ml = mean(&l);
            let g = |k: f64| {
                let (mut a, mut b) = (0.0, 0.0);
                for v in &l {
                    let w = (k * v).exp();
                    a += w * v;
                    b += w;
                }
                a / b - 1.0 / k - ml
            };
            let mut hi = 1.0;
            while g(hi) < 0.0 && hi < 1e6 {
                hi *= 2.0;
            }
            let k = crate::optimize::bisect(g, 1e-6, hi, 100);
            let scale = max * (l.iter().map(|v| (k * v).exp()).sum::<f64>() / nf).powf(1.0 / k);
            Distribution::Weibull { shape: k, scale }
        }
        Family::Beta => {
            // The support is widened slightly so every point has positive density.
            let pad = (max - min) / nf;
            let (lo, hi) = (min - pad, max + pad);
            let u: Vec<f64> = values.iter().map(|v| (v - lo) / (hi - lo)).collect();
            let (mu, var) = (mean(&u), variance(&u));
            let g1 = u.iter().map(|v| v.ln()).sum::<f64>() / nf;
            let g2 = u.iter().map(|v| (-v).ln_1p()).sum::<f64>() / nf;
            let common = (mu * (1.0 - mu) / var - 1.0).max(0.1);
            let (mut a, mut b) = (mu * common, (1.0 - mu) * common);
            for _ in 0..200 {
                let ds = digamma(a + b);
                let (f1, f2) = (ds - digamma(a) + g1, ds - digamma(b) + g2);
                let t = trigamma(a + b);
                let (h11, h22) = (t - trigamma(a), t - trigamma(b));
                let det = h11 * h22 - t * t;
                let (da, db) = ((f1 * h22 - f2 * t) / det, (f2 * h11 - f1 * t) / det);
                let mut step = 1.0;
                while a - step * da <= 0.0 || b - step * db <= 0.0 {
                    step /= 2.0;
                }
                a -= step * da;
                b -= step * db;
                if da.abs() < 1e-11 * a && db.abs() < 1e-11 * b {
                    break;
                }
            }
            Distribution::Beta { alpha: a, beta: b, min: lo, max: hi }
        }
        Family::Triangular => {
            let pad = (max - min) / nf;
            let (lo, hi) = (min - pad, max + pad);
            // For fixed limits the likelihood peaks at an order statistic.
            let s = sorted(values);
            let step = (n / 400).max(1);
            let ll = |c: f64| {
                let d = Distribution::Triangular { min: lo, mode: c, max: hi };
                values.iter().map(|v| d.ln_pdf(*v)).sum::<f64>()
            };
            let mut best = (f64::NEG_INFINITY, s[n / 2]);
            for c in s.iter().step_by(step) {
                let v = ll(*c);
                if v > best.0 {
                    best = (v, *c);
                }
            }
            Distribution::Triangular { min: lo, mode: best.1, max: hi }
        }
    };
    dist.validate()?;
    Ok(dist)
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct FitResult {
    pub distribution: Distribution,
    pub log_likelihood: f64,
    pub aic: f64,
    pub bic: f64,
    pub ks: f64,
    pub ks_p_value: f64,
    pub anderson_darling: f64,
}

pub fn evaluate(values: &[f64], distribution: Distribution) -> FitResult {
    let n = values.len();
    let nf = n as f64;
    let ll: f64 = values.iter().map(|v| distribution.ln_pdf(*v)).sum();
    let s = sorted(values);
    let u: Vec<f64> = s.iter().map(|v| distribution.cdf(*v)).collect();
    let mut ks: f64 = 0.0;
    let mut ad = 0.0;
    for i in 0..n {
        ks = ks.max((i as f64 + 1.0) / nf - u[i]).max(u[i] - i as f64 / nf);
        let a = u[i].clamp(1e-300, 1.0);
        let b = (1.0 - u[n - 1 - i]).clamp(1e-16, 1.0);
        ad += (2.0 * i as f64 + 1.0) * (a.ln() + b.ln());
    }
    let k = distribution.family().parameters() as f64;
    FitResult {
        distribution,
        log_likelihood: ll,
        aic: 2.0 * k - 2.0 * ll,
        bic: k * nf.ln() - 2.0 * ll,
        ks,
        ks_p_value: kolmogorov_sf(ks, n),
        anderson_darling: -nf - ad / nf,
    }
}

/// Fits every compatible family, ordered by AIC.
pub fn fit_all(values: &[f64], families: &[Family]) -> Result<Vec<FitResult>> {
    let mut out = Vec::new();
    let mut first_error = None;
    for f in families {
        match fit_family(values, *f) {
            Ok(d) => {
                let r = evaluate(values, d);
                if r.aic.is_finite() {
                    out.push(r);
                }
            }
            Err(e) => {
                first_error.get_or_insert(e);
            }
        }
    }
    if out.is_empty() {
        return Err(first_error.unwrap_or_else(|| StatError::invalid("Ninguna distribución es compatible con los datos.")));
    }
    out.sort_by(|a, b| a.aic.total_cmp(&b.aic));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stataxis_core::rng::{open_uniform, seeded_rng};

    fn sample(d: Distribution, n: usize) -> Vec<f64> {
        let mut rng = seeded_rng(11, 0);
        (0..n).map(|_| d.quantile(open_uniform(&mut rng))).collect()
    }

    #[test]
    fn recovers_parameters() {
        let cases = [
            Distribution::Normal { mean: 5.0, std: 2.0 },
            Distribution::Lognormal { mu: 1.0, sigma: 0.5 },
            Distribution::Gamma { shape: 3.0, scale: 2.0 },
            Distribution::Weibull { shape: 1.8, scale: 10.0 },
            Distribution::Exponential { rate: 0.4 },
            // Shapes close to one reach both ends, so the support is identifiable.
            Distribution::Beta { alpha: 1.5, beta: 1.2, min: 0.0, max: 1.0 },
            Distribution::Triangular { min: 0.0, mode: 3.0, max: 10.0 },
        ];
        for d in cases {
            let v = sample(d, 20_000);
            let f = fit_family(&v, d.family()).unwrap();
            for ((name, a), (_, b)) in f.parameters().iter().zip(d.parameters()) {
                assert!((a - b).abs() < 0.06 * (1.0 + b.abs()), "{d:?} {name}: {a} vs {b}");
            }
            assert!(evaluate(&v, f).ks_p_value > 0.01, "{d:?}");
        }
    }

    #[test]
    fn gamma_score_equations_hold() {
        let v = sample(Distribution::Gamma { shape: 0.7, scale: 3.0 }, 500);
        let Distribution::Gamma { shape, scale } = fit_family(&v, Family::Gamma).unwrap() else { panic!() };
        let mean_log = v.iter().map(|x| x.ln()).sum::<f64>() / 500.0;
        assert!((digamma(shape) + scale.ln() - mean_log).abs() < 1e-9);
        assert!((shape * scale - mean(&v)).abs() < 1e-9);
    }

    #[test]
    fn quantile_inverts_cdf_and_pdf_integrates() {
        for d in [
            Distribution::Normal { mean: -1.0, std: 3.0 },
            Distribution::Lognormal { mu: 0.0, sigma: 1.0 },
            Distribution::Gamma { shape: 2.5, scale: 1.5 },
            Distribution::Beta { alpha: 2.0, beta: 3.0, min: -1.0, max: 4.0 },
            Distribution::Weibull { shape: 2.0, scale: 3.0 },
            Distribution::Triangular { min: 0.0, mode: 1.0, max: 4.0 },
        ] {
            for p in [0.001, 0.1, 0.5, 0.9, 0.999] {
                assert!((d.cdf(d.quantile(p)) - p).abs() < 1e-8, "{d:?} {p}");
            }
            let (a, b) = (d.quantile(0.1), d.quantile(0.9));
            let h = (b - a) / 20_000.0;
            let area: f64 = (0..20_000).map(|i| d.pdf(a + (f64::from(i) + 0.5) * h) * h).sum();
            assert!((area - 0.8).abs() < 1e-5, "{d:?} {area}");
        }
    }

    #[test]
    fn ranking_prefers_the_true_family() {
        let v = sample(Distribution::Lognormal { mu: 2.0, sigma: 0.8 }, 3_000);
        let r = fit_all(&v, &Family::ALL).unwrap();
        assert_eq!(r[0].distribution.family(), Family::Lognormal);
        let negative: Vec<f64> = v.iter().map(|x| -x).collect();
        assert!(fit_all(&negative, &[Family::Gamma]).is_err());
    }

    #[test]
    fn trigamma_reference() {
        let pi2_6 = std::f64::consts::PI.powi(2) / 6.0;
        assert!((trigamma(1.0) - pi2_6).abs() < 1e-10);
        assert!((trigamma(2.0) - (pi2_6 - 1.0)).abs() < 1e-10);
    }
}
