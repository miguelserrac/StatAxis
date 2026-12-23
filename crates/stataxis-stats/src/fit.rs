//! Maximum likelihood fitting of continuous distributions.

use stataxis_core::{t, tf};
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
    Logistic { location: f64, scale: f64 },
    /// The scale is the median.
    Loglogistic { shape: f64, scale: f64 },
    /// Largest extreme value.
    GumbelMax { location: f64, scale: f64 },
    /// Smallest extreme value.
    GumbelMin { location: f64, scale: f64 },
    Laplace { location: f64, scale: f64 },
    Rayleigh { scale: f64 },
    Pareto { shape: f64, min: f64 },
    InverseGaussian { mean: f64, shape: f64 },
    BirnbaumSaunders { shape: f64, scale: f64 },
    HalfNormal { scale: f64 },
    StudentT { location: f64, scale: f64, df: f64 },
    ChiSquare { df: f64 },
    F { df1: f64, df2: f64 },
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
    Logistic,
    Loglogistic,
    GumbelMax,
    GumbelMin,
    Laplace,
    Rayleigh,
    Pareto,
    InverseGaussian,
    BirnbaumSaunders,
    HalfNormal,
    StudentT,
    ChiSquare,
    F,
}

impl Family {
    /// The usual ones to describe an uncertain quantity.
    pub const COMMON: [Self; 8] = [
        Self::Normal,
        Self::Lognormal,
        Self::Gamma,
        Self::Beta,
        Self::Weibull,
        Self::Exponential,
        Self::Uniform,
        Self::Triangular,
    ];

    pub const ALL: [Self; 21] = [
        Self::Normal,
        Self::Lognormal,
        Self::Gamma,
        Self::Beta,
        Self::Weibull,
        Self::Exponential,
        Self::Uniform,
        Self::Triangular,
        Self::Logistic,
        Self::Loglogistic,
        Self::GumbelMax,
        Self::GumbelMin,
        Self::Laplace,
        Self::Rayleigh,
        Self::Pareto,
        Self::InverseGaussian,
        Self::BirnbaumSaunders,
        Self::HalfNormal,
        Self::StudentT,
        Self::ChiSquare,
        Self::F,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Lognormal => "Lognormal",
            Self::Gamma => "Gamma",
            Self::Beta => t!("Beta escalada"),
            Self::Weibull => "Weibull",
            Self::Exponential => t!("Exponencial"),
            Self::Uniform => t!("Uniforme"),
            Self::Triangular => "Triangular",
            Self::Logistic => t!("Logística"),
            Self::Loglogistic => t!("Loglogística"),
            Self::GumbelMax => t!("Gumbel (máximo)"),
            Self::GumbelMin => t!("Gumbel (mínimo)"),
            Self::Laplace => "Laplace",
            Self::Rayleigh => "Rayleigh",
            Self::Pareto => "Pareto",
            Self::InverseGaussian => t!("Gaussiana inversa"),
            Self::BirnbaumSaunders => "Birnbaum-Saunders",
            Self::HalfNormal => t!("Seminormal"),
            Self::StudentT => t!("t de Student"),
            Self::ChiSquare => t!("Chi-cuadrado"),
            Self::F => t!("F de Fisher"),
        }
    }

    fn parameters(self) -> usize {
        match self {
            Self::Exponential | Self::Rayleigh | Self::HalfNormal | Self::ChiSquare => 1,
            Self::Triangular | Self::StudentT => 3,
            Self::Beta => 4,
            _ => 2,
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
            Self::Logistic { .. } => Family::Logistic,
            Self::Loglogistic { .. } => Family::Loglogistic,
            Self::GumbelMax { .. } => Family::GumbelMax,
            Self::GumbelMin { .. } => Family::GumbelMin,
            Self::Laplace { .. } => Family::Laplace,
            Self::Rayleigh { .. } => Family::Rayleigh,
            Self::Pareto { .. } => Family::Pareto,
            Self::InverseGaussian { .. } => Family::InverseGaussian,
            Self::BirnbaumSaunders { .. } => Family::BirnbaumSaunders,
            Self::HalfNormal { .. } => Family::HalfNormal,
            Self::StudentT { .. } => Family::StudentT,
            Self::ChiSquare { .. } => Family::ChiSquare,
            Self::F { .. } => Family::F,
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
            Self::Logistic { scale, .. } | Self::GumbelMax { scale, .. } | Self::GumbelMin { scale, .. } | Self::Laplace { scale, .. } => scale > 0.0,
            Self::Rayleigh { scale } | Self::HalfNormal { scale } => scale > 0.0,
            Self::Loglogistic { shape, scale } | Self::BirnbaumSaunders { shape, scale } => shape > 0.0 && scale > 0.0,
            Self::Pareto { shape, min } => shape > 0.0 && min > 0.0,
            Self::InverseGaussian { mean, shape } => mean > 0.0 && shape > 0.0,
            Self::StudentT { scale, df, .. } => scale > 0.0 && df > 0.0,
            Self::ChiSquare { df } => df > 0.0,
            Self::F { df1, df2 } => df1 > 0.0 && df2 > 0.0,
        };
        if ok && self.parameters().iter().all(|p| p.1.is_finite()) {
            Ok(())
        } else {
            Err(StatError::invalid(tf!("Parámetros no válidos para la distribución {}: {}.", self.family().label(), self.describe())))
        }
    }

    pub fn parameters(&self) -> Vec<(&'static str, f64)> {
        match *self {
            Self::Normal { mean, std } => vec![("μ", mean), ("σ", std)],
            Self::Lognormal { mu, sigma } => vec![("μ log", mu), ("σ log", sigma)],
            Self::Gamma { shape, scale } | Self::Weibull { shape, scale } => {
                vec![(t!("forma"), shape), (t!("escala"), scale)]
            }
            Self::Beta { alpha, beta, min, max } => {
                vec![("α", alpha), ("β", beta), (t!("mín"), min), (t!("máx"), max)]
            }
            Self::Exponential { rate } => vec![("λ", rate)],
            Self::Uniform { min, max } => vec![(t!("mín"), min), (t!("máx"), max)],
            Self::Triangular { min, mode, max } => vec![(t!("mín"), min), (t!("moda"), mode), (t!("máx"), max)],
            Self::Logistic { location, scale } | Self::GumbelMax { location, scale } | Self::GumbelMin { location, scale } | Self::Laplace { location, scale } => {
                vec![(t!("posición"), location), (t!("escala"), scale)]
            }
            Self::Loglogistic { shape, scale } | Self::BirnbaumSaunders { shape, scale } => vec![(t!("forma"), shape), (t!("escala"), scale)],
            Self::Rayleigh { scale } | Self::HalfNormal { scale } => vec![(t!("escala"), scale)],
            Self::Pareto { shape, min } => vec![(t!("forma"), shape), (t!("mín"), min)],
            Self::InverseGaussian { mean, shape } => vec![("μ", mean), (t!("forma"), shape)],
            Self::StudentT { location, scale, df } => vec![(t!("posición"), location), (t!("escala"), scale), (t!("gl"), df)],
            Self::ChiSquare { df } => vec![(t!("gl"), df)],
            Self::F { df1, df2 } => vec![(t!("gl numerador"), df1), (t!("gl denominador"), df2)],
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
            Self::Logistic { location, scale } => {
                let z = ((x - location) / scale).abs();
                -z - 2.0 * (-z).exp().ln_1p() - scale.ln()
            }
            Self::Loglogistic { shape, scale } => {
                if x <= 0.0 {
                    return NEG;
                }
                let z = shape * (x / scale).ln();
                -z.abs() - 2.0 * (-z.abs()).exp().ln_1p() + shape.ln() - x.ln()
            }
            Self::GumbelMax { location, scale } => {
                let z = (x - location) / scale;
                -z - (-z).exp() - scale.ln()
            }
            Self::GumbelMin { location, scale } => {
                let z = (x - location) / scale;
                z - z.exp() - scale.ln()
            }
            Self::Laplace { location, scale } => -(x - location).abs() / scale - (2.0 * scale).ln(),
            Self::Rayleigh { scale } => {
                if x <= 0.0 {
                    return NEG;
                }
                x.ln() - 2.0 * scale.ln() - 0.5 * (x / scale).powi(2)
            }
            Self::Pareto { shape, min } => {
                if x < min {
                    return NEG;
                }
                shape.ln() + shape * min.ln() - (shape + 1.0) * x.ln()
            }
            Self::InverseGaussian { mean, shape } => {
                if x <= 0.0 {
                    return NEG;
                }
                0.5 * shape.ln() - half_ln_2pi - 1.5 * x.ln() - shape * (x - mean).powi(2) / (2.0 * mean * mean * x)
            }
            Self::BirnbaumSaunders { shape, scale } => {
                if x <= 0.0 {
                    return NEG;
                }
                let r = (x / scale).sqrt();
                (r + 1.0 / r).ln() - (2.0 * shape * x).ln() - half_ln_2pi - 0.5 * ((r - 1.0 / r) / shape).powi(2)
            }
            Self::HalfNormal { scale } => {
                if x < 0.0 {
                    return NEG;
                }
                std::f64::consts::LN_2 - half_ln_2pi - scale.ln() - 0.5 * (x / scale).powi(2)
            }
            Self::StudentT { location, scale, df } => {
                let z = (x - location) / scale;
                // The ratio of gammas loses its digits for many degrees of freedom.
                let c = if df > 1e6 { -half_ln_2pi } else { ln_gamma((df + 1.0) / 2.0) - ln_gamma(df / 2.0) - 0.5 * (df * std::f64::consts::PI).ln() };
                c - scale.ln() - (df + 1.0) / 2.0 * (z * z / df).ln_1p()
            }
            Self::ChiSquare { df } => {
                if x <= 0.0 {
                    return NEG;
                }
                let k = df / 2.0;
                (k - 1.0) * x.ln() - x / 2.0 - k * std::f64::consts::LN_2 - ln_gamma(k)
            }
            Self::F { df1, df2 } => {
                if x <= 0.0 {
                    return NEG;
                }
                let (a, b) = (df1 / 2.0, df2 / 2.0);
                let q = df1 * x / df2;
                a * (df1 / df2).ln() + (a - 1.0) * x.ln() - (a + b) * q.ln_1p() - ln_beta(a, b)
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
            Self::Logistic { location, scale } => 1.0 / (1.0 + (-(x - location) / scale).exp()),
            Self::GumbelMax { location, scale } => (-(-(x - location) / scale).exp()).exp(),
            Self::GumbelMin { location, scale } => -(-((x - location) / scale).exp()).exp_m1(),
            Self::Laplace { location, scale } => {
                let z = (x - location) / scale;
                if z < 0.0 { 0.5 * z.exp() } else { 1.0 - 0.5 * (-z).exp() }
            }
            Self::StudentT { location, scale, df } => crate::dist::t_cdf((x - location) / scale, df),
            _ if x <= 0.0 => 0.0,
            Self::Loglogistic { shape, scale } => 1.0 / (1.0 + (x / scale).powf(-shape)),
            Self::Rayleigh { scale } => -(-0.5 * (x / scale).powi(2)).exp_m1(),
            Self::Pareto { shape, min } => if x <= min { 0.0 } else { 1.0 - (min / x).powf(shape) },
            Self::InverseGaussian { mean, shape } => {
                let r = (shape / x).sqrt();
                // The product of a huge and a tiny number, computed with logarithms.
                (norm_cdf(r * (x / mean - 1.0)) + (2.0 * shape / mean + ln_norm_cdf(-r * (x / mean + 1.0))).exp()).min(1.0)
            }
            Self::BirnbaumSaunders { shape, scale } => {
                let r = (x / scale).sqrt();
                norm_cdf((r - 1.0 / r) / shape)
            }
            Self::HalfNormal { scale } => 1.0 - crate::dist::norm_two_sided(x / scale),
            Self::ChiSquare { df } => gamma_lr(df / 2.0, x / 2.0),
            Self::F { df1, df2 } => {
                let q = df1 * x;
                if q.is_finite() { beta_reg(df1 / 2.0, df2 / 2.0, q / (q + df2)) } else { 1.0 }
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
            Self::Logistic { location, scale } => location + scale * (p.ln() - (-p).ln_1p()),
            Self::Loglogistic { shape, scale } => scale * ((p.ln() - (-p).ln_1p()) / shape).exp(),
            Self::GumbelMax { location, scale } => location - scale * (-p.ln()).ln(),
            Self::GumbelMin { location, scale } => location + scale * (-(-p).ln_1p()).ln(),
            Self::Laplace { location, scale } => {
                if p < 0.5 { location + scale * (2.0 * p).ln() } else { location - scale * (2.0 * (1.0 - p)).ln() }
            }
            Self::Rayleigh { scale } => scale * (-2.0 * (-p).ln_1p()).sqrt(),
            Self::Pareto { shape, min } => min * (-(-p).ln_1p() / shape).exp(),
            Self::BirnbaumSaunders { shape, scale } => {
                let z = shape * norm_quantile(p) / 2.0;
                scale * (z + (z * z + 1.0).sqrt()).powi(2)
            }
            Self::HalfNormal { scale } => -scale * norm_quantile((1.0 - p) / 2.0),
            Self::StudentT { location, scale, df } => location + scale * crate::dist::t_quantile(p, df),
            Self::ChiSquare { df } => Gamma::new(df / 2.0, 1.0).map_or(f64::NAN, |g| 2.0 * g.inverse_cdf(p)),
            Self::InverseGaussian { .. } | Self::F { .. } => self.invert(p),
        }
    }

    /// Quantile of a positive distribution without closed form, by bisection of
    /// its cumulative function on a logarithmic scale.
    fn invert(&self, p: f64) -> f64 {
        if !(0.0..=1.0).contains(&p) {
            return f64::NAN;
        }
        if p == 0.0 || p == 1.0 {
            return if p == 0.0 { 0.0 } else { f64::INFINITY };
        }
        let (mut lo, mut hi) = (-1.0, 1.0);
        while self.cdf(f64::exp(lo)) > p && lo > -700.0 {
            lo *= 2.0;
        }
        while self.cdf(f64::exp(hi)) < p && hi < 700.0 {
            hi *= 2.0;
        }
        crate::optimize::bisect(|t| self.cdf(t.exp()) - p, lo, hi, 80).exp()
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
            Self::Logistic { location, .. } | Self::Laplace { location, .. } => location,
            Self::Loglogistic { shape, scale } => {
                let b = std::f64::consts::PI / shape;
                if shape > 1.0 { scale * b / b.sin() } else { f64::NAN }
            }
            Self::GumbelMax { location, scale } => location + EULER * scale,
            Self::GumbelMin { location, scale } => location - EULER * scale,
            Self::Rayleigh { scale } => scale * (std::f64::consts::PI / 2.0).sqrt(),
            Self::Pareto { shape, min } => if shape > 1.0 { shape * min / (shape - 1.0) } else { f64::NAN },
            Self::InverseGaussian { mean, .. } => mean,
            Self::BirnbaumSaunders { shape, scale } => scale * (1.0 + shape * shape / 2.0),
            Self::HalfNormal { scale } => scale * (2.0 / std::f64::consts::PI).sqrt(),
            Self::StudentT { location, df, .. } => if df > 1.0 { location } else { f64::NAN },
            Self::ChiSquare { df } => df,
            Self::F { df2, .. } => if df2 > 2.0 { df2 / (df2 - 2.0) } else { f64::NAN },
        }
    }
}

const EULER: f64 = 0.577_215_664_901_532_9;

fn ln_norm_cdf(z: f64) -> f64 {
    if z > -30.0 {
        return norm_cdf(z).ln();
    }
    let i = 1.0 / (z * z);
    -0.5 * z * z - (-z).ln() - 0.5 * (2.0 * std::f64::consts::PI).ln() + (-i + 3.0 * i * i).ln_1p()
}

/// Maximises the likelihood of a family over free parameters.
fn climb(values: &[f64], start: &[f64], step: &[f64], build: impl Fn(&[f64]) -> Distribution) -> Distribution {
    let cost = |x: &[f64]| {
        let d = build(x);
        -values.iter().map(|v| d.ln_pdf(*v)).sum::<f64>() / values.len() as f64
    };
    build(&crate::optimize::nelder_mead(cost, start, step, 600, 1e-13).x)
}

fn gumbel_max(values: &[f64]) -> (f64, f64) {
    let m = mean(values);
    // Referred to the minimum so that the exponentials stay in (0, 1].
    let low = values.iter().copied().fold(f64::INFINITY, f64::min);
    let sums = |b: f64| {
        values.iter().fold((0.0, 0.0), |(s, w), v| {
            let k = ((low - v) / b).exp();
            (s + v * k, w + k)
        })
    };
    let g = |b: f64| {
        let (s, w) = sums(b);
        b - m + s / w
    };
    let sd = variance(values).sqrt();
    let b = crate::optimize::bisect(g, sd * 1e-3, sd * 10.0, 200);
    let (_, w) = sums(b);
    (low - b * (w / values.len() as f64).ln(), b)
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
        return Err(StatError::insufficient(t!("el ajuste de distribuciones"), 8, n));
    }
    let nf = n as f64;
    let (min, max) = values
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
    if min == max {
        return Err(StatError::invalid(t!("La columna es constante: no hay distribución que ajustar.")));
    }
    let positive = || {
        if min > 0.0 {
            Ok(())
        } else {
            Err(StatError::invalid(tf!("La distribución {} exige valores estrictamente positivos.", family.label())))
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
                return Err(StatError::invalid(t!("La distribución Exponencial exige valores no negativos.")));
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
        Family::Logistic => {
            let sd = variance(values).sqrt() * 3f64.sqrt() / std::f64::consts::PI;
            climb(values, &[m, sd.ln()], &[sd / 2.0, 0.2], |x| Distribution::Logistic { location: x[0], scale: x[1].exp() })
        }
        Family::Loglogistic => {
            positive()?;
            let l: Vec<f64> = values.iter().map(|v| v.ln()).collect();
            let sd = variance(&l).sqrt() * 3f64.sqrt() / std::f64::consts::PI;
            climb(values, &[mean(&l), sd.ln()], &[sd / 2.0, 0.2], |x| Distribution::Loglogistic { shape: (-x[1]).exp(), scale: x[0].exp() })
        }
        Family::GumbelMax => {
            let (location, scale) = gumbel_max(values);
            Distribution::GumbelMax { location, scale }
        }
        Family::GumbelMin => {
            let (location, scale) = gumbel_max(&values.iter().map(|v| -v).collect::<Vec<_>>());
            Distribution::GumbelMin { location: -location, scale }
        }
        Family::Laplace => {
            let location = crate::descriptive::median(values);
            Distribution::Laplace { location, scale: values.iter().map(|v| (v - location).abs()).sum::<f64>() / nf }
        }
        Family::Rayleigh => {
            positive()?;
            Distribution::Rayleigh { scale: (values.iter().map(|v| v * v).sum::<f64>() / (2.0 * nf)).sqrt() }
        }
        Family::HalfNormal => {
            if min < 0.0 {
                return Err(StatError::invalid(t!("La distribución Seminormal exige valores no negativos.")));
            }
            Distribution::HalfNormal { scale: (values.iter().map(|v| v * v).sum::<f64>() / nf).sqrt() }
        }
        Family::Pareto => {
            positive()?;
            Distribution::Pareto { shape: nf / values.iter().map(|v| (v / min).ln()).sum::<f64>(), min }
        }
        Family::InverseGaussian => {
            positive()?;
            Distribution::InverseGaussian { mean: m, shape: nf / values.iter().map(|v| 1.0 / v - 1.0 / m).sum::<f64>() }
        }
        Family::BirnbaumSaunders => {
            positive()?;
            // Likelihood equation of the scale, between the harmonic and the arithmetic means.
            let r = nf / values.iter().map(|v| 1.0 / v).sum::<f64>();
            let k = |b: f64| nf / values.iter().map(|v| 1.0 / (b + v)).sum::<f64>();
            let scale = crate::optimize::bisect(|b| b * b - b * (2.0 * r + k(b)) + r * (m + k(b)), r, m, 200);
            Distribution::BirnbaumSaunders { shape: (m / scale + scale / r - 2.0).sqrt(), scale }
        }
        Family::StudentT => {
            let sd = variance(values).sqrt();
            climb(values, &[crate::descriptive::median(values), (sd * 0.8).ln(), 1.6], &[sd / 4.0, 0.2, 0.5], |x| Distribution::StudentT { location: x[0], scale: x[1].exp(), df: x[2].clamp(-3.0, 12.0).exp() })
        }
        Family::ChiSquare => {
            positive()?;
            let target = values.iter().map(|v| (v / 2.0).ln()).sum::<f64>() / nf;
            let k = crate::optimize::bisect(|t: f64| digamma(t.exp()) - target, -12.0, 25.0, 200).exp();
            Distribution::ChiSquare { df: 2.0 * k }
        }
        Family::F => {
            positive()?;
            climb(values, &[1.5, 1.5], &[0.5, 0.5], |x| Distribution::F { df1: x[0].clamp(-3.0, 12.0).exp(), df2: x[1].clamp(-3.0, 12.0).exp() })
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
    /// Largest excess of the empirical distribution over the fitted one, and the opposite.
    pub d_plus: f64,
    pub d_minus: f64,
    pub ks_p_value: f64,
    pub anderson_darling: f64,
}

pub fn evaluate(values: &[f64], distribution: Distribution) -> FitResult {
    let n = values.len();
    let nf = n as f64;
    let ll: f64 = values.iter().map(|v| distribution.ln_pdf(*v)).sum();
    let s = sorted(values);
    let u: Vec<f64> = s.iter().map(|v| distribution.cdf(*v)).collect();
    let (mut d_plus, mut d_minus) = (0.0f64, 0.0f64);
    let mut ad = 0.0;
    for i in 0..n {
        d_plus = d_plus.max((i as f64 + 1.0) / nf - u[i]);
        d_minus = d_minus.max(u[i] - i as f64 / nf);
        let a = u[i].clamp(1e-300, 1.0);
        let b = (1.0 - u[n - 1 - i]).clamp(1e-16, 1.0);
        ad += (2.0 * i as f64 + 1.0) * (a.ln() + b.ln());
    }
    let ks = d_plus.max(d_minus);
    let k = distribution.family().parameters() as f64;
    FitResult {
        distribution,
        log_likelihood: ll,
        aic: 2.0 * k - 2.0 * ll,
        bic: k * nf.ln() - 2.0 * ll,
        ks,
        d_plus,
        d_minus,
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
        return Err(first_error.unwrap_or_else(|| StatError::invalid(t!("Ninguna distribución es compatible con los datos."))));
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

    /// Values of an independent implementation (SciPy 1.x).
    #[test]
    fn new_families_match_reference_functions() {
        use Distribution as D;
        // Density and cumulative at 2.5, quantiles 5 % and 90 %, mean.
        let cases = [
            (D::Logistic { location: 1.0, scale: 2.0 }, [0.108947496881, 0.679178699175, -4.88887795833, 5.39444915467, 1.0]),
            (D::Loglogistic { shape: 3.0, scale: 2.0 }, [0.268749475099, 0.661375661376, 0.749512353569, 4.1601676461, 2.41839915231]),
            (D::GumbelMax { location: 1.0, scale: 2.0 }, [0.14726615762, 0.623524916257, -1.19437740073, 5.50073465462, 2.1544313298]),
            (D::GumbelMin { location: 1.0, scale: 2.0 }, [0.127435210412, 0.87960773792, -4.94039049808, 2.6680648905, -0.154431329803]),
            (D::Laplace { location: 1.0, scale: 2.0 }, [0.118091638185, 0.763816723629, -3.60517018599, 4.21887582487, 1.0]),
            (D::Rayleigh { scale: 2.0 }, [0.286145851107, 0.542166638228, 0.640582824544, 4.29193205258, 2.50662827463]),
            (D::Pareto { shape: 3.0, min: 1.5 }, [0.2592, 0.784, 1.52586715229, 3.23165203505, 2.25]),
            (D::InverseGaussian { mean: 2.0, shape: 5.0 }, [0.212002825875, 0.746706389835, 0.655868355243, 3.61320684105, 2.0]),
            (D::BirnbaumSaunders { shape: 0.5, scale: 2.0 }, [0.290581606569, 0.672639576991, 0.897891756008, 3.75631330812, 2.25]),
            (D::HalfNormal { scale: 2.0 }, [0.182649085389, 0.788700452666, 0.125413555886, 3.2897072539, 1.59576912161]),
            (D::StudentT { location: 1.0, scale: 2.0, df: 4.0 }, [0.134941041166, 0.752520283334, -3.26369357265, 4.06641254812, 1.0]),
            (D::ChiSquare { df: 5.0 }, [0.15060199389, 0.223504928877, 1.14547622606, 9.23635689978, 5.0]),
            (D::F { df1: 3.0, df2: 12.0 }, [0.0911772319725, 0.890845287605, 0.11435575671, 2.60552492083, 1.2]),
        ];
        for (d, r) in cases {
            let own = [d.pdf(2.5), d.cdf(2.5), d.quantile(0.05), d.quantile(0.9), d.mean()];
            for (a, b) in own.iter().zip(r) {
                assert!((a - b).abs() < 1e-8 * (1.0 + b.abs()), "{d:?}: {own:?} vs {r:?}");
            }
        }
    }

    /// Maximum likelihood by SciPy on the same twenty values.
    #[test]
    fn new_families_match_reference_fits() {
        let x = [1.2, 2.7, 3.1, 0.8, 4.4, 2.2, 6.9, 1.9, 3.6, 2.4, 5.2, 1.1, 2.9, 3.3, 9.7, 0.6, 2.0, 4.8, 1.6, 3.9];
        #[rustfmt::skip]
        let cases: [(Family, &[f64], f64); 12] = [
            (Family::Logistic, &[2.93894543, 1.12927287], -42.840854697),
            (Family::Loglogistic, &[2.52886429, 2.64940903], -40.159524683),
            (Family::GumbelMax, &[2.28635677, 1.50193349], -40.501035497),
            (Family::GumbelMin, &[4.41880021, 2.73835861], -48.939303646),
            (Family::Rayleigh, &[2.7382933], -41.353075974),
            (Family::InverseGaussian, &[3.215, 5.38835195], -39.946850684),
            (Family::BirnbaumSaunders, &[0.72607403, 2.53912861], -39.784012513),
            (Family::HalfNormal, &[3.87253142], -41.593995458),
            (Family::StudentT, &[2.78859788, 1.47103079, 3.30439723], -42.509602883),
            (Family::ChiSquare, &[3.51679352], -40.516354457),
            (Family::Laplace, &[2.8, 1.565], -42.820660091),
            (Family::Pareto, &[0.6859456328, 0.6], -46.479455362),
        ];
        for (f, parameters, ll) in cases {
            let d = fit_family(&x, f).unwrap();
            for ((_, a), b) in d.parameters().iter().zip(parameters) {
                assert!((a - b).abs() < 2e-5 * (1.0 + b.abs()), "{d:?} vs {parameters:?}");
            }
            assert!((evaluate(&x, d).log_likelihood - ll).abs() < 1e-7, "{f:?}");
        }
        // The likelihood of F grows without bound in its first parameter here.
        assert!((evaluate(&x, fit_family(&x, Family::F).unwrap()).log_likelihood + 47.4861).abs() < 1e-3);
        let e = evaluate(&x, fit_family(&x, Family::Logistic).unwrap());
        assert!((e.d_plus - 0.0707432).abs() < 1e-5 && (e.d_minus - 0.1119281).abs() < 1e-5 && e.ks == e.d_minus);
    }

    #[test]
    fn trigamma_reference() {
        let pi2_6 = std::f64::consts::PI.powi(2) / 6.0;
        assert!((trigamma(1.0) - pi2_6).abs() < 1e-10);
        assert!((trigamma(2.0) - (pi2_6 - 1.0)).abs() < 1e-10);
    }
}
