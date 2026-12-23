//! Probability distributions of the uncertain inputs.

use stataxis_core::{t, tf};
use rayon::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::{Result, StatError};
use stataxis_stats::fit::Distribution;

/// Distribución de una entrada incierta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "family", rename_all = "snake_case")]
pub enum InputDistribution {
    Normal { mean: f64, std: f64 },
    /// `mu` y `sigma` son la media y la desviación típica del logaritmo.
    Lognormal { mu: f64, sigma: f64 },
    Triangular { min: f64, mode: f64, max: f64 },
    /// Beta-PERT con mínimo, valor más probable y máximo.
    Pert { min: f64, mode: f64, max: f64 },
    Uniform { min: f64, max: f64 },
    /// Beta escalada al intervalo [min, max].
    Beta { alpha: f64, beta: f64, min: f64, max: f64 },
    /// Valores con sus probabilidades (se normalizan para que sumen 1).
    Discrete { values: Vec<f64>, probabilities: Vec<f64> },
    Poisson { lambda: f64 },
    Gamma { shape: f64, scale: f64 },
    Weibull { shape: f64, scale: f64 },
    Exponential { rate: f64 },
}

impl TryFrom<Distribution> for InputDistribution {
    type Error = StatError;

    fn try_from(d: Distribution) -> Result<Self> {
        Ok(match d {
            Distribution::Normal { mean, std } => Self::Normal { mean, std },
            Distribution::Lognormal { mu, sigma } => Self::Lognormal { mu, sigma },
            Distribution::Gamma { shape, scale } => Self::Gamma { shape, scale },
            Distribution::Beta { alpha, beta, min, max } => Self::Beta { alpha, beta, min, max },
            Distribution::Weibull { shape, scale } => Self::Weibull { shape, scale },
            Distribution::Exponential { rate } => Self::Exponential { rate },
            Distribution::Uniform { min, max } => Self::Uniform { min, max },
            Distribution::Triangular { min, mode, max } => Self::Triangular { min, mode, max },
            _ => return Err(StatError::invalid(tf!("La distribución {} no se puede usar como entrada de una simulación.", d.family().label()))),
        })
    }
}

impl InputDistribution {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Normal { .. } => "Normal",
            Self::Lognormal { .. } => "Lognormal",
            Self::Triangular { .. } => "Triangular",
            Self::Pert { .. } => "PERT",
            Self::Uniform { .. } => t!("Uniforme"),
            Self::Beta { .. } => "Beta",
            Self::Discrete { .. } => t!("Discreta"),
            Self::Poisson { .. } => "Poisson",
            Self::Gamma { .. } => "Gamma",
            Self::Weibull { .. } => "Weibull",
            Self::Exponential { .. } => t!("Exponencial"),
        }
    }

    /// Equivalent continuous distribution, when there is one.
    fn continuous(&self) -> Option<Distribution> {
        Some(match *self {
            Self::Normal { mean, std } => Distribution::Normal { mean, std },
            Self::Lognormal { mu, sigma } => Distribution::Lognormal { mu, sigma },
            Self::Triangular { min, mode, max } => Distribution::Triangular { min, mode, max },
            Self::Pert { min, mode, max } => {
                let r = max - min;
                Distribution::Beta { alpha: 1.0 + 4.0 * (mode - min) / r, beta: 1.0 + 4.0 * (max - mode) / r, min, max }
            }
            Self::Uniform { min, max } => Distribution::Uniform { min, max },
            Self::Beta { alpha, beta, min, max } => Distribution::Beta { alpha, beta, min, max },
            Self::Gamma { shape, scale } => Distribution::Gamma { shape, scale },
            Self::Weibull { shape, scale } => Distribution::Weibull { shape, scale },
            Self::Exponential { rate } => Distribution::Exponential { rate },
            Self::Discrete { .. } | Self::Poisson { .. } => return None,
        })
    }

    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Pert { min, mode, max } => {
                if !(min.is_finite() && max.is_finite() && min < max && min <= mode && mode <= max) {
                    return Err(StatError::invalid(t!("PERT necesita mínimo ≤ más probable ≤ máximo, con mínimo < máximo.")));
                }
                Ok(())
            }
            Self::Discrete { values, probabilities } => {
                if values.is_empty() || values.len() != probabilities.len() {
                    return Err(StatError::invalid(t!("La distribución discreta necesita la misma cantidad de valores y probabilidades.")));
                }
                if values.iter().any(|v| !v.is_finite())
                    || probabilities.iter().any(|p| !(p.is_finite() && *p >= 0.0))
                    || probabilities.iter().sum::<f64>() <= 0.0
                {
                    return Err(StatError::invalid(t!("Las probabilidades deben ser no negativas y sumar más de cero.")));
                }
                Ok(())
            }
            Self::Poisson { lambda } => {
                if *lambda > 0.0 && *lambda <= 1e6 {
                    Ok(())
                } else {
                    Err(StatError::invalid(t!("Poisson necesita λ entre 0 y 1.000.000.")))
                }
            }
            _ => self.continuous().map_or(Ok(()), |d| d.validate()),
        }
    }

    /// Theoretical mean.
    pub fn mean(&self) -> f64 {
        match self {
            Self::Discrete { values, probabilities } => {
                values.iter().zip(probabilities).map(|(v, p)| v * p).sum::<f64>() / probabilities.iter().sum::<f64>()
            }
            Self::Poisson { lambda } => *lambda,
            _ => self.continuous().map_or(f64::NAN, |d| d.mean()),
        }
    }

    /// Steps `(value, cumulative probability)` of the discrete families.
    fn steps(&self) -> Vec<(f64, f64)> {
        match self {
            Self::Discrete { values, probabilities } => {
                let total: f64 = probabilities.iter().sum();
                let mut v: Vec<(f64, f64)> = values.iter().copied().zip(probabilities.iter().map(|p| p / total)).collect();
                v.sort_by(|a, b| a.0.total_cmp(&b.0));
                accumulate(v)
            }
            Self::Poisson { lambda } => {
                let sd = lambda.sqrt();
                let lo = (lambda - 12.0 * sd - 20.0).max(0.0).floor();
                let hi = (lambda + 12.0 * sd + 40.0).ceil();
                let v = (0..=(hi - lo) as usize)
                    .map(|i| {
                        let k = lo + i as f64;
                        (k, (k * lambda.ln() - lambda - statrs::function::gamma::ln_gamma(k + 1.0)).exp())
                    })
                    .collect();
                accumulate(v)
            }
            _ => vec![],
        }
    }

    /// Inverse CDF applied to a vector of uniforms.
    pub fn quantiles(&self, u: &[f64]) -> Vec<f64> {
        let Some(d) = self.continuous() else {
            let steps = self.steps();
            let last = steps.len() - 1;
            return u.iter().map(|p| steps[steps.partition_point(|s| s.1 < *p).min(last)].0).collect();
        };
        if !matches!(d, Distribution::Beta { .. } | Distribution::Gamma { .. }) || u.len() < 2_000 {
            return u.par_iter().map(|p| d.quantile(*p)).collect();
        }
        // The incomplete beta and gamma functions are costly to invert, so
        // the start comes from a table and is polished with Newton steps.
        const CELLS: usize = 2_000;
        const TAIL: f64 = 1e-3;
        let grid: Vec<f64> = (0..=CELLS).into_par_iter().map(|i| d.quantile(TAIL + (1.0 - 2.0 * TAIL) * i as f64 / CELLS as f64)).collect();
        u.par_iter()
            .map(|p| {
                let pos = (p - TAIL) / (1.0 - 2.0 * TAIL) * CELLS as f64;
                if pos < 0.0 || pos >= CELLS as f64 {
                    return d.quantile(*p);
                }
                let i = pos as usize;
                let (lo, hi) = (grid[i], grid[i + 1]);
                let mut x = lo + (hi - lo) * (pos - i as f64);
                for _ in 0..2 {
                    let step = (d.cdf(x) - p) / d.pdf(x);
                    if step.is_finite() {
                        x = (x - step).clamp(lo, hi);
                    }
                }
                x
            })
            .collect()
    }

    /// Points of the density (or of the probabilities) for the preview curve.
    pub fn curve(&self) -> Result<Curve> {
        self.validate()?;
        if let Some(d) = self.continuous() {
            let (lo, hi) = match d {
                Distribution::Uniform { min, max } | Distribution::Triangular { min, max, .. } | Distribution::Beta { min, max, .. } => (min, max),
                _ => (d.quantile(0.001), d.quantile(0.995)),
            };
            let pad = if matches!(d, Distribution::Uniform { .. }) { 0.1 * (hi - lo) } else { 0.0 };
            let (a, b) = (lo - pad, hi + pad);
            let x: Vec<f64> = (0..=120).map(|i| a + (b - a) * f64::from(i) / 120.0).collect();
            let y = x.iter().map(|x| { let v = d.pdf(*x); if v.is_finite() { v } else { 0.0 } }).collect();
            return Ok(Curve { discrete: false, x, y, mean: self.mean(), p5: d.quantile(0.05), p95: d.quantile(0.95) });
        }
        let steps = self.steps();
        let mut previous = 0.0;
        let (mut x, mut y) = (vec![], vec![]);
        for (v, c) in &steps {
            if c - previous > 1e-6 {
                x.push(*v);
                y.push(c - previous);
            }
            previous = *c;
        }
        let q = self.quantiles(&[0.05, 0.95]);
        Ok(Curve { discrete: true, x, y, mean: self.mean(), p5: q[0], p95: q[1] })
    }
}

fn accumulate(mut v: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    let mut acc = 0.0;
    for s in &mut v {
        acc += s.1;
        s.1 = acc;
    }
    v
}

#[derive(Debug, Clone, Serialize)]
pub struct Curve {
    pub discrete: bool,
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub mean: f64,
    pub p5: f64,
    pub p95: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(n: usize) -> Vec<f64> {
        (0..n).map(|i| (i as f64 + 0.5) / n as f64).collect()
    }

    fn sample_mean(d: &InputDistribution) -> f64 {
        d.quantiles(&grid(20_000)).iter().sum::<f64>() / 20_000.0
    }

    #[test]
    fn means_match_the_theory() {
        for d in [
            InputDistribution::Normal { mean: 3.0, std: 2.0 },
            InputDistribution::Pert { min: 10.0, mode: 12.0, max: 20.0 },
            InputDistribution::Triangular { min: 0.0, mode: 1.0, max: 5.0 },
            InputDistribution::Poisson { lambda: 7.5 },
            InputDistribution::Poisson { lambda: 40_000.0 },
            InputDistribution::Discrete { values: vec![3.0, 1.0, 10.0], probabilities: vec![2.0, 5.0, 3.0] },
            InputDistribution::Beta { alpha: 2.0, beta: 5.0, min: -1.0, max: 1.0 },
            InputDistribution::Gamma { shape: 2.0, scale: 3.0 },
        ] {
            d.validate().unwrap();
            let (m, t) = (sample_mean(&d), d.mean());
            assert!((m - t).abs() < 2e-3 * t.abs().max(1.0), "{d:?}: {m} vs {t}");
        }
        // PERT mean is (min + 4 mode + max) / 6.
        assert!((InputDistribution::Pert { min: 10.0, mode: 12.0, max: 20.0 }.mean() - 13.0).abs() < 1e-12);
    }

    #[test]
    fn fast_quantiles_are_exact() {
        let d = InputDistribution::Pert { min: 0.0, mode: 0.1, max: 1.0 };
        let c = d.continuous().unwrap();
        let u = grid(5_000);
        for (p, x) in u.iter().zip(d.quantiles(&u)) {
            assert!((c.cdf(x) - p).abs() < 1e-10, "{p}");
        }
    }

    #[test]
    fn validation_and_curves() {
        for d in [
            InputDistribution::Pert { min: 1.0, mode: 0.0, max: 2.0 },
            InputDistribution::Discrete { values: vec![1.0], probabilities: vec![0.0] },
            InputDistribution::Discrete { values: vec![1.0, 2.0], probabilities: vec![1.0] },
            InputDistribution::Poisson { lambda: 0.0 },
            InputDistribution::Normal { mean: 0.0, std: -1.0 },
        ] {
            assert!(d.validate().is_err() && d.curve().is_err());
        }
        let c = InputDistribution::Discrete { values: vec![1.0, 2.0], probabilities: vec![1.0, 3.0] }.curve().unwrap();
        assert!(c.discrete && c.y == [0.25, 0.75]);
        let json = r#"{"family":"triangular","min":1,"mode":2,"max":3}"#;
        assert_eq!(serde_json::from_str::<InputDistribution>(json).unwrap(), InputDistribution::Triangular { min: 1.0, mode: 2.0, max: 3.0 });
    }
}
