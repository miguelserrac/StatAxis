//! Accelerated failure time: `ln(T) = x'β + σ·ε` by maximum likelihood, with
//! observations known exactly or only within limits.

use super::cox::{dot, inverse, quadratic, times};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::{t, Result, RunContext, StatError};
use stataxis_stats::dist::{norm_cdf, norm_pdf, norm_quantile};

const CONTEXT: &str = t!("la regresión de datos de vida");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    #[default]
    Weibull,
    Exponential,
    Lognormal,
    Loglogistic,
}

impl Family {
    pub const ALL: [Self; 4] = [Self::Weibull, Self::Exponential, Self::Lognormal, Self::Loglogistic];
    pub fn label(self) -> &'static str {
        match self {
            Self::Weibull => "Weibull",
            Self::Exponential => t!("Exponencial"),
            Self::Lognormal => t!("Lognormal"),
            Self::Loglogistic => t!("Log-logística"),
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Weibull => "weibull",
            Self::Exponential => "exponential",
            Self::Lognormal => "lognormal",
            Self::Loglogistic => "loglogistic",
        }
    }
    /// Whether the covariates also multiply the hazard.
    pub fn proportional(self) -> bool {
        matches!(self, Self::Weibull | Self::Exponential)
    }

    /// Logarithm of the density with its first two derivatives.
    fn density(self, z: f64) -> [f64; 3] {
        match self {
            Self::Lognormal => [-0.5 * z * z - 0.5 * (2.0 * std::f64::consts::PI).ln(), -z, -1.0],
            Self::Loglogistic => {
                let f = logistic(z);
                [z - 2.0 * softplus(z), 1.0 - 2.0 * f, -2.0 * f * (1.0 - f)]
            }
            _ => [z - z.exp(), 1.0 - z.exp(), -z.exp()],
        }
    }
    /// Logarithm of the survival with its first two derivatives.
    fn upper(self, z: f64) -> [f64; 3] {
        match self {
            Self::Lognormal => {
                if z > 30.0 {
                    // Mills' ratio, where the tail has no digits left.
                    let h = z + 1.0 / z - 2.0 / z.powi(3);
                    return [-0.5 * z * z - 0.5 * (2.0 * std::f64::consts::PI).ln() - h.ln(), -h, -h * (h - z)];
                }
                let s = norm_cdf(-z);
                let h = norm_pdf(z) / s;
                [s.ln(), -h, -h * (h - z)]
            }
            Self::Loglogistic => {
                let f = logistic(z);
                [-softplus(z), -f, -f * (1.0 - f)]
            }
            _ => [-z.exp(), -z.exp(), -z.exp()],
        }
    }
    /// Logarithm of the probability of failure with its first two derivatives.
    fn lower(self, z: f64) -> [f64; 3] {
        match self {
            Self::Lognormal | Self::Loglogistic => {
                let [l, a, b] = self.upper(-z);
                [l, -a, b]
            }
            _ => {
                let e = z.exp();
                // e / (exp(e) - 1), which tends to 1.
                let r = if e < 1e-8 { 1.0 - e / 2.0 } else if e > 700.0 { 0.0 } else { e / e.exp_m1() };
                [(-(-e).exp_m1()).ln(), r, r * (1.0 - e - r)]
            }
        }
    }
    fn pdf(self, z: f64) -> f64 {
        self.density(z)[0].exp()
    }
    pub fn survival(self, z: f64) -> f64 {
        self.upper(z)[0].exp()
    }
    pub fn log_survival(self, z: f64) -> f64 {
        self.upper(z)[0]
    }
    /// Position of a probability of failure.
    pub fn position(self, p: f64) -> f64 {
        match self {
            Self::Lognormal => norm_quantile(p),
            Self::Loglogistic => (p / (1.0 - p)).ln(),
            _ => (-(-p).ln_1p()).ln(),
        }
    }
    /// Probability between two points, from the tail that keeps more digits.
    fn between(self, a: f64, b: f64) -> f64 {
        match self {
            Self::Lognormal | Self::Loglogistic if a < 0.0 => self.survival(-b) - self.survival(-a),
            Self::Weibull | Self::Exponential => self.survival(a) * -(a.exp() - b.exp()).exp_m1(),
            _ => self.survival(a) - self.survival(b),
        }
    }
}

fn logistic(z: f64) -> f64 {
    1.0 / (1.0 + (-z).exp())
}
fn softplus(z: f64) -> f64 {
    if z > 0.0 { z + (-z).exp().ln_1p() } else { z.exp().ln_1p() }
}

/// What is known of a life, in logarithms.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Life {
    Exact(f64),
    /// Still working at that time.
    Right(f64),
    /// Failed before that time.
    Left(f64),
    Interval(f64, f64),
}

impl Life {
    pub fn is_failure(self) -> bool {
        !matches!(self, Self::Right(_))
    }
    /// A value to start from.
    fn middle(self) -> f64 {
        match self {
            Self::Exact(y) | Self::Right(y) | Self::Left(y) => y,
            Self::Interval(a, b) => (a + b) / 2.0,
        }
    }
}

/// Lives and matrix of the model by rows, with the constant included.
#[derive(Debug, Clone)]
pub struct Data {
    pub y: Vec<Life>,
    pub x: Vec<f64>,
    pub p: usize,
    /// Scale of each row, when there is more than one.
    pub scale: Vec<usize>,
}

#[derive(Debug, Clone)]
pub struct Fit {
    pub family: Family,
    pub beta: Vec<f64>,
    /// Logarithms of the scales; zero for the exponential.
    pub tau: Vec<f64>,
    /// Covariance of the coefficients and the logarithms of the scales.
    pub covariance: Vec<Vec<f64>>,
    pub log_likelihood: f64,
    pub infinite: Vec<Option<f64>>,
    pub iterations: usize,
}

impl Data {
    pub fn n(&self) -> usize {
        self.y.len()
    }
    pub fn row(&self, i: usize) -> &[f64] {
        &self.x[i * self.p..(i + 1) * self.p]
    }
    pub fn select(&self, columns: &[usize]) -> Self {
        let x = (0..self.n()).flat_map(|i| columns.iter().map(move |j| self.x[i * self.p + j])).collect();
        Self { x, p: columns.len(), ..self.clone() }
    }

    /// Columns that are not a combination of the previous ones.
    pub fn independent(&self) -> Vec<usize> {
        let a = |j: usize, k: usize| (0..self.n()).map(|i| self.x[i * self.p + j] * self.x[i * self.p + k]).sum::<f64>();
        let mut keep: Vec<usize> = vec![];
        let mut l: Vec<Vec<f64>> = vec![];
        for j in 0..self.p {
            let own = a(j, j);
            if own <= 0.0 {
                continue;
            }
            let mut r: Vec<f64> = vec![];
            for (k, row) in keep.iter().zip(&l) {
                let s = a(j, *k) / (own * a(*k, *k)).sqrt() - dot(&row[..r.len()], &r);
                r.push(s / row[r.len()]);
            }
            let rest = 1.0 - dot(&r, &r);
            if rest > 1e-10 {
                r.push(rest.sqrt());
                keep.push(j);
                l.push(r);
            }
        }
        keep
    }

    /// Log-likelihood of the times, its gradient and the observed information.
    fn derivatives(&self, family: Family, beta: &[f64], tau: &[f64]) -> (f64, Vec<f64>, Vec<Vec<f64>>) {
        let (p, q) = (self.p, self.p + if family == Family::Exponential { 0 } else { tau.len() });
        let mut l = 0.0;
        let mut u = vec![0.0; q];
        let mut info = vec![vec![0.0; q]; q];
        for (i, life) in self.y.iter().enumerate() {
            let x = self.row(i);
            let k = self.scale[i];
            let s = tau[k].exp();
            let m = dot(x, beta);
            let at = |y: f64| (y - m) / s;
            // Slopes over beta, over tau and the second derivatives.
            let (mut b, mut t, mut bb, mut bt, mut tt) = (0.0, 0.0, 0.0, 0.0, 0.0);
            let mut add = |z: f64, a: f64, c: f64| {
                b -= a / s;
                t -= a * z;
                bb += c / (s * s);
                bt += (c * z + a) / s;
                tt += c * z * z + a * z;
            };
            match *life {
                Life::Exact(y) => {
                    let z = at(y);
                    let [g, a, c] = family.density(z);
                    l += g - tau[k] - y;
                    add(z, a, c);
                    t -= 1.0;
                }
                Life::Right(y) => {
                    let z = at(y);
                    let [g, a, c] = family.upper(z);
                    l += g;
                    add(z, a, c);
                }
                Life::Left(y) => {
                    let z = at(y);
                    let [g, a, c] = family.lower(z);
                    l += g;
                    add(z, a, c);
                }
                Life::Interval(lo, hi) => {
                    let (za, zb) = (at(lo), at(hi));
                    let d = family.between(za, zb);
                    let (fa, fb) = (family.pdf(za) / d, family.pdf(zb) / d);
                    l += d.ln();
                    add(za, -fa, -fa * family.density(za)[1] - fa * fa);
                    add(zb, fb, fb * family.density(zb)[1] - fb * fb);
                    let c = fa * fb;
                    bb += 2.0 * c / (s * s);
                    bt += c * (za + zb) / s;
                    tt += 2.0 * c * za * zb;
                }
            }
            for a in 0..p {
                u[a] += b * x[a];
                for c in 0..=a {
                    info[a][c] -= bb * x[a] * x[c];
                }
                if q > p {
                    info[p + k][a] -= bt * x[a];
                }
            }
            if q > p {
                u[p + k] += t;
                info[p + k][p + k] -= tt;
            }
        }
        for a in 0..q {
            for c in 0..a {
                info[c][a] = info[a][c];
            }
        }
        (l, u, info)
    }

    pub fn fit(&self, family: Family, ctx: &RunContext) -> Result<Fit> {
        let (n, p) = (self.n(), self.p);
        let failed = || StatError::NotConverged(CONTEXT.into());
        let scales = self.scale.iter().max().map_or(1, |s| s + 1);
        let fixed = family == Family::Exponential;
        // Least squares over the observed values.
        let y: Vec<f64> = self.y.iter().map(|l| l.middle()).collect();
        let xx: Vec<Vec<f64>> = (0..p).map(|a| (0..p).map(|b| (0..n).map(|i| self.x[i * p + a] * self.x[i * p + b]).sum()).collect()).collect();
        let xy: Vec<f64> = (0..p).map(|a| (0..n).map(|i| self.x[i * p + a] * y[i]).sum()).collect();
        let mut beta = times(&inverse(&xx).ok_or_else(failed)?, &xy);
        let spread = ((0..n).map(|i| (y[i] - dot(self.row(i), &beta)).powi(2)).sum::<f64>() / n as f64).sqrt();
        let mut tau = vec![if fixed { 0.0 } else { spread.max(1e-3).ln() }; scales];
        let sd: Vec<f64> = (0..p)
            .map(|j| {
                let m = (0..n).map(|i| self.x[i * p + j]).sum::<f64>() / n as f64;
                ((0..n).map(|i| (self.x[i * p + j] - m).powi(2)).sum::<f64>() / n as f64).sqrt()
            })
            .collect();
        let mut now = self.derivatives(family, &beta, &tau);
        // A start too far away leaves some interval without probability.
        for _ in 0..40 {
            if now.0.is_finite() {
                break;
            }
            if fixed {
                beta[0] += 0.5;
            } else {
                tau.iter_mut().for_each(|t| *t += 0.5);
            }
            now = self.derivatives(family, &beta, &tau);
        }
        if !now.0.is_finite() {
            return Err(failed());
        }
        let mut infinite = vec![None; p];
        let mut iterations = 0;
        let mut damping = 0.0f64;
        let covariance = loop {
            ctx.check()?;
            let (l, u, info) = &now;
            // Away from the maximum the information may not be positive.
            let v = loop {
                let a: Vec<Vec<f64>> = info.iter().enumerate().map(|(i, r)| r.iter().enumerate().map(|(j, v)| if i == j { v + damping * v.abs().max(1e-8) } else { *v }).collect()).collect();
                match inverse(&a) {
                    Some(v) => break v,
                    None if damping > 1e8 => return Err(failed()),
                    None => damping = (damping * 4.0).max(1e-3),
                }
            };
            let step = times(&v, u);
            let gain = dot(&step, u);
            if damping == 0.0 {
                if gain < 1e-9 * (1.0 + l.abs() * 1e-3) {
                    for j in 0..p {
                        let sigma = tau.iter().copied().fold(f64::NEG_INFINITY, f64::max).exp();
                        if (step[j] * sd[j]).abs() > 0.02 * sigma {
                            infinite[j] = Some(step[j].signum());
                        }
                    }
                }
                if gain < 1e-18 * (1.0 + l.abs()) || infinite.iter().any(Option::is_some) {
                    break v;
                }
            }
            iterations += 1;
            if iterations > 200 {
                return Err(failed());
            }
            let mut size = 1.0;
            let moved = loop {
                let b: Vec<f64> = beta.iter().zip(&step).map(|(b, s)| b + size * s).collect();
                let t: Vec<f64> = if fixed { tau.clone() } else { tau.iter().zip(&step[p..]).map(|(t, s)| t + (size * s).clamp(-2.0, 2.0)).collect() };
                let next = self.derivatives(family, &b, &t);
                if next.0.is_finite() && next.0 >= l - 1e-12 * (1.0 + l.abs()) {
                    (beta, tau) = (b, t);
                    break Some(next);
                }
                size /= 4.0;
                if size < 1e-6 {
                    break None;
                }
            };
            match moved {
                Some(next) => {
                    now = next;
                    damping = if damping < 1e-2 { 0.0 } else { damping / 8.0 };
                }
                None if damping > 1e8 => return Err(failed()),
                None => damping = (damping * 8.0).max(1e-3),
            }
        };
        Ok(Fit { family, beta, tau, covariance, log_likelihood: now.0, infinite, iterations })
    }
}

impl Fit {
    pub fn sigma(&self) -> f64 {
        self.tau[0].exp()
    }
    pub fn parameters(&self) -> f64 {
        (self.beta.len() + if self.family == Family::Exponential { 0 } else { self.tau.len() }) as f64
    }
    pub fn aic(&self) -> f64 {
        2.0 * self.parameters() - 2.0 * self.log_likelihood
    }
    pub fn error(&self, j: usize) -> f64 {
        self.covariance[j][j].sqrt()
    }
    /// Standard error of a combination of the coefficients and of the
    /// logarithm of the scale.
    pub fn error_of(&self, x: &[f64], scale: f64) -> f64 {
        let g: Vec<f64> = if self.family == Family::Exponential { x.to_vec() } else { x.iter().copied().chain([scale]).collect() };
        quadratic(&self.covariance, &g).max(0.0).sqrt()
    }
    /// Life at which a proportion has failed, with its interval.
    pub fn percentile(&self, x: &[f64], p: f64, z: f64) -> [f64; 3] {
        let w = self.sigma() * self.family.position(p);
        let (m, e) = (dot(x, &self.beta) + w, self.error_of(x, w));
        [m.exp(), (m - z * e).exp(), (m + z * e).exp()]
    }
    /// Probability of surviving a time, with its interval.
    pub fn reliability(&self, x: &[f64], time: f64, z: f64) -> [f64; 3] {
        if time <= 0.0 {
            return [1.0; 3];
        }
        let s = self.sigma();
        let w = (time.ln() - dot(x, &self.beta)) / s;
        let e = self.error_of(&x.iter().map(|x| -x / s).collect::<Vec<_>>(), -w);
        [w, w + z * e, w - z * e].map(|w| self.family.survival(w))
    }
    /// Combination of the coefficients, as a factor with its interval.
    pub fn factor(&self, x: &[f64], z: f64) -> [f64; 3] {
        let (m, e) = (dot(x, &self.beta), self.error_of(x, 0.0));
        [m.exp(), (m - z * e).exp(), (m + z * e).exp()]
    }
}

/// Turnbull's estimate of the probability of failure for lives known within
/// limits: points where it jumps and its middle value there.
pub fn turnbull(lives: &[Life], limit: usize) -> Option<Vec<(f64, f64)>> {
    const INF: f64 = f64::INFINITY;
    let limits: Vec<(f64, f64)> = lives
        .iter()
        .map(|l| match *l {
            Life::Exact(y) => (y, y),
            Life::Right(y) => (y, INF),
            Life::Left(y) => (-INF, y),
            Life::Interval(a, b) => (a, b),
        })
        .collect();
    // Innermost intervals: a lower limit followed at once by an upper one. An
    // open lower limit goes after an upper one of the same value.
    let mut ends: Vec<(f64, u8)> = limits.iter().flat_map(|(a, b)| if a == b { [(*a, 0), (*b, 1)] } else { [(*a, 2), (*b, 1)] }).collect();
    ends.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut cells: Vec<(f64, f64)> = ends.windows(2).filter(|w| w[0].1 != 1 && w[1].1 == 1).map(|w| (w[0].0, w[1].0)).collect();
    cells.dedup();
    let m = cells.len();
    if m == 0 || lives.len().saturating_mul(m) > limit {
        return None;
    }
    let range: Vec<(usize, usize)> = limits
        .iter()
        .map(|(a, b)| {
            let from = cells.partition_point(|c| if a == b { c.1 < *a } else { c.0 < *a || (c.0 == *a && c.1 == *a) });
            (from, cells.partition_point(|c| c.1 <= *b))
        })
        .collect();
    let n = lives.len() as f64;
    let mut mass = vec![1.0 / m as f64; m];
    for _ in 0..5_000 {
        let mut next = vec![0.0; m];
        for (a, b) in &range {
            let total: f64 = mass[*a..*b].iter().sum();
            if total > 0.0 {
                for k in *a..*b {
                    next[k] += mass[k] / (total * n);
                }
            }
        }
        let change = mass.iter().zip(&next).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        mass = next;
        if change < 1e-9 {
            break;
        }
    }
    let mut below = 0.0;
    let mut out = vec![];
    for (c, w) in cells.iter().zip(&mass) {
        let middle = below + w / 2.0;
        below += w;
        if c.0.is_finite() && c.1.is_finite() && *w > 1e-7 && middle > 0.0 && middle < 1.0 {
            out.push(((c.0 + c.1) / 2.0, middle));
        }
    }
    Some(out)
}
