//! Classic forecasting methods (constant mean, random walk, trend, moving
//! average, exponential smoothing, Holt and Holt-Winters) and smoothers.

use stataxis_core::{t, tf, Result, StatError};
use stataxis_stats::dist::{norm_quantile, t_quantile};
use stataxis_stats::optimize::nelder_mead;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Classic {
    Mean,
    RandomWalk,
    Drift,
    /// Repeats the last cycle of this length.
    SeasonalNaive(usize),
    Trend,
    /// Mean of the last observations.
    MovingAverage(usize),
    Exponential,
    Holt,
    HoltWinters { period: usize, multiplicative: bool },
}

#[derive(Debug, Clone)]
pub struct Projection {
    /// One-step-ahead predictions; NaN while the method starts.
    pub fitted: Vec<f64>,
    pub mean: Vec<f64>,
    pub std_error: Vec<f64>,
    /// Degrees of freedom when the interval follows Student's t.
    pub df: Option<f64>,
    pub parameters: Vec<(&'static str, f64)>,
    /// Estimated quantities, for the information criteria.
    pub count: usize,
}

impl Projection {
    pub fn interval(&self, level: f64) -> (Vec<f64>, Vec<f64>) {
        let q = match self.df {
            Some(df) => t_quantile(0.5 + level / 2.0, df),
            None => norm_quantile(0.5 + level / 2.0),
        };
        let side = |s: f64| self.mean.iter().zip(&self.std_error).map(|(m, e)| m + s * q * e).collect();
        (side(-1.0), side(1.0))
    }
}

/// Level, slope and one seasonal value for each position of the cycle.
#[derive(Debug, Clone)]
struct State {
    level: f64,
    slope: f64,
    seasonal: Vec<f64>,
}

#[derive(Debug, Clone, Copy)]
struct Weights {
    alpha: f64,
    beta: f64,
    gamma: f64,
    multiplicative: bool,
}

impl Weights {
    fn new(p: &[f64], multiplicative: bool) -> Self {
        let at = |i: usize| p.get(i).map_or(0.0, |v| v.clamp(0.0, 1.0));
        Self { alpha: at(0), beta: at(1), gamma: at(2), multiplicative }
    }

    fn predict(&self, s: &State, i: usize) -> f64 {
        let base = s.level + s.slope;
        match s.seasonal.get(i % s.seasonal.len().max(1)) {
            None => base,
            Some(k) if self.multiplicative => base * k,
            Some(k) => base + k,
        }
    }

    /// Holt-Winters recursions, as published by Winters (1960).
    fn update(&self, s: &mut State, i: usize, y: f64) {
        let period = s.seasonal.len();
        let k = if period > 0 { s.seasonal[i % period] } else { 0.0 };
        let clean = if period > 0 && self.multiplicative { y / k } else { y - k };
        let level = self.alpha * clean + (1.0 - self.alpha) * (s.level + s.slope);
        s.slope = self.beta * (level - s.level) + (1.0 - self.beta) * s.slope;
        s.level = level;
        if period > 0 {
            let now = if self.multiplicative { y / level } else { y - level };
            s.seasonal[i % period] = self.gamma * now + (1.0 - self.gamma) * k;
        }
    }

    /// Fitted values from position `from`, sum of squares and final state.
    fn run(&self, y: &[f64], from: usize, start: &State) -> (Vec<f64>, f64, State) {
        let mut s = start.clone();
        let mut sse = 0.0;
        let mut fitted = vec![f64::NAN; from];
        for (i, v) in y.iter().enumerate().skip(from) {
            let f = self.predict(&s, i);
            sse += (v - f).powi(2);
            fitted.push(f);
            self.update(&mut s, i, *v);
        }
        (fitted, sse, s)
    }
}

/// Starting level, slope and seasonal pattern from the first two cycles:
/// centred moving average and a line through it.
fn first_cycles(y: &[f64], m: usize, multiplicative: bool) -> State {
    let y = &y[..2 * m];
    let trend = centred(y, m);
    let mut seasonal: Vec<f64> = (0..m)
        .map(|k| {
            let v: Vec<f64> = (k..2 * m).step_by(m).filter(|i| trend[*i].is_finite()).map(|i| if multiplicative { y[i] / trend[i] } else { y[i] - trend[i] }).collect();
            v.iter().sum::<f64>() / v.len() as f64
        })
        .collect();
    let mean = seasonal.iter().sum::<f64>() / m as f64;
    seasonal.iter_mut().for_each(|s| if multiplicative { *s /= mean } else { *s -= mean });
    let known: Vec<f64> = trend.into_iter().filter(|v| v.is_finite()).collect();
    let (level, slope) = straight(&known);
    State { level, slope, seasonal }
}

/// Intercept and slope of a line on 1, 2, 3…
fn straight(y: &[f64]) -> (f64, f64) {
    let n = y.len() as f64;
    let (mx, my) = ((n + 1.0) / 2.0, y.iter().sum::<f64>() / n);
    let sxx = n * (n * n - 1.0) / 12.0;
    let slope = if sxx > 0.0 { y.iter().enumerate().map(|(i, v)| (i as f64 + 1.0 - mx) * (v - my)).sum::<f64>() / sxx } else { 0.0 };
    (my - slope * mx, slope)
}

/// Standard errors of the forecasts: effect of every future shock on the
/// following periods, exact for linear recursions and of first order for the
/// multiplicative one.
fn spread(w: &Weights, s: &State, n: usize, h: usize, sigma: f64) -> (Vec<f64>, Vec<f64>) {
    let path = |shock: Option<usize>| {
        let mut s = s.clone();
        (0..h)
            .map(|j| {
                let f = w.predict(&s, n + j) + if shock == Some(j) { sigma } else { 0.0 };
                w.update(&mut s, n + j, f);
                f
            })
            .collect::<Vec<f64>>()
    };
    let mean = path(None);
    let mut variance = vec![0.0; h];
    // Without a seasonal part the effect only depends on the distance.
    if s.seasonal.is_empty() {
        let first = path(Some(0));
        let mut sum = 0.0;
        for j in 0..h {
            sum += (first[j] - mean[j]).powi(2);
            variance[j] = sum;
        }
    } else {
        for k in 0..h {
            path(Some(k)).iter().zip(&mean).zip(&mut variance).skip(k).for_each(|((a, b), v)| *v += (a - b).powi(2));
        }
    }
    (mean, variance.into_iter().map(f64::sqrt).collect())
}

/// Smoothing weights with the least squared one-step error, searched from
/// the best points of a grid.
fn best_weights(k: usize, sse: impl Fn(&[f64]) -> f64) -> Vec<f64> {
    const GRID: [f64; 5] = [0.05, 0.25, 0.5, 0.75, 0.95];
    let mut starts: Vec<(f64, Vec<f64>)> = (0..GRID.len().pow(k as u32))
        .map(|c| {
            let p: Vec<f64> = (0..k).map(|j| GRID[c / GRID.len().pow(j as u32) % GRID.len()]).collect();
            (sse(&p), p)
        })
        .collect();
    starts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let best = starts
        .iter()
        .take(3)
        .map(|(_, p)| {
            let first = nelder_mead(&sse, p, &vec![0.1; k], 600, 1e-12);
            nelder_mead(&sse, &first.x, &vec![0.02; k], 600, 1e-14)
        })
        .min_by(|a, b| a.value.total_cmp(&b.value));
    best.map_or(vec![0.3; k], |b| b.x.iter().map(|v| v.clamp(0.0, 1.0)).collect())
}

/// Fits a classic method and forecasts `h` periods.
pub fn project(y: &[f64], how: Classic, h: usize) -> Result<Projection> {
    let n = y.len();
    let nf = n as f64;
    let needed = match how {
        Classic::HoltWinters { period, .. } => 2 * period + 3,
        Classic::SeasonalNaive(m) | Classic::MovingAverage(m) => m + 2,
        _ => 5,
    };
    if n < needed {
        return Err(StatError::insufficient(t!("este método de previsión"), needed, n));
    }
    let last = y[n - 1];
    let sse = |f: &[f64]| y.iter().zip(f).filter(|(_, f)| f.is_finite()).map(|(y, f)| (y - f).powi(2)).sum::<f64>();
    let steps = |f: &dyn Fn(f64) -> f64| (1..=h).map(|j| f(j as f64)).collect::<Vec<f64>>();
    let lagged = |k: usize, add: f64| (0..n).map(|i| if i < k { f64::NAN } else { y[i - k] + add }).collect::<Vec<f64>>();
    Ok(match how {
        Classic::Mean => {
            let m = y.iter().sum::<f64>() / nf;
            let fitted = vec![m; n];
            let s = (sse(&fitted) / (nf - 1.0) * (1.0 + 1.0 / nf)).sqrt();
            Projection { fitted, mean: vec![m; h], std_error: vec![s; h], df: Some(nf - 1.0), parameters: vec![(t!("Media"), m)], count: 1 }
        }
        Classic::RandomWalk => {
            let fitted = lagged(1, 0.0);
            let s = (sse(&fitted) / (nf - 1.0)).sqrt();
            Projection { fitted, mean: vec![last; h], std_error: steps(&|j| s * j.sqrt()), df: None, parameters: vec![], count: 0 }
        }
        Classic::Drift => {
            let b = (last - y[0]) / (nf - 1.0);
            let fitted = lagged(1, b);
            let s = (sse(&fitted) / (nf - 2.0)).sqrt();
            Projection { fitted, mean: steps(&|j| last + b * j), std_error: steps(&|j| s * (j * (1.0 + j / (nf - 1.0))).sqrt()), df: None, parameters: vec![(t!("Deriva"), b)], count: 1 }
        }
        Classic::SeasonalNaive(m) => {
            let fitted = lagged(m, 0.0);
            let s = (sse(&fitted) / (n - m) as f64).sqrt();
            let mean = (0..h).map(|j| y[n - m + j % m]).collect();
            Projection { fitted, mean, std_error: (0..h).map(|j| s * ((j / m + 1) as f64).sqrt()).collect(), df: None, parameters: vec![], count: 0 }
        }
        Classic::Trend => {
            let (a, b) = straight(y);
            let fitted: Vec<f64> = (1..=n).map(|i| a + b * i as f64).collect();
            let s2 = sse(&fitted) / (nf - 2.0);
            let sxx = nf * (nf * nf - 1.0) / 12.0;
            let mid = (nf + 1.0) / 2.0;
            Projection {
                fitted,
                mean: steps(&|j| a + b * (nf + j)),
                std_error: steps(&|j| (s2 * (1.0 + 1.0 / nf + (nf + j - mid).powi(2) / sxx)).sqrt()),
                df: Some(nf - 2.0),
                parameters: vec![(t!("Ordenada en el origen"), a), (t!("Pendiente"), b)],
                count: 2,
            }
        }
        Classic::MovingAverage(k) => {
            let window = |i: usize| y[i - k..i].iter().sum::<f64>() / k as f64;
            let fitted: Vec<f64> = (0..n).map(|i| if i < k { f64::NAN } else { window(i) }).collect();
            let s2 = sse(&fitted) / (n - k) as f64;
            // Weight of a past shock when each value is the mean of the last k.
            let mut psi = vec![1.0];
            let mut variance = vec![s2];
            for j in 1..h {
                psi.push(psi[j.saturating_sub(k)..j].iter().sum::<f64>() / k as f64);
                variance.push(variance[j - 1] + s2 * psi[j] * psi[j]);
            }
            Projection { fitted, mean: vec![window(n); h], std_error: variance.into_iter().take(h).map(f64::sqrt).collect(), df: None, parameters: vec![(t!("Observaciones de la media"), k as f64)], count: 1 }
        }
        Classic::Exponential | Classic::Holt | Classic::HoltWinters { .. } => {
            let (from, start, k, multiplicative) = match how {
                Classic::Exponential => (1, State { level: y[0], slope: 0.0, seasonal: vec![] }, 1, false),
                Classic::Holt => (2, State { level: y[1], slope: y[1] - y[0], seasonal: vec![] }, 2, false),
                Classic::HoltWinters { period, multiplicative } => {
                    if multiplicative && y.iter().any(|v| *v <= 0.0) {
                        return Err(StatError::invalid(t!("Holt-Winters multiplicativo necesita valores positivos.")));
                    }
                    (period, first_cycles(y, period, multiplicative), 3, multiplicative)
                }
                _ => unreachable!(),
            };
            let p = best_weights(k, |p| {
                let sse = Weights::new(p, multiplicative).run(y, from, &start).1;
                // Outside the unit interval the search is pushed back.
                sse * (1.0 + p.iter().map(|v| (v - v.clamp(0.0, 1.0)).abs()).sum::<f64>())
            });
            let w = Weights::new(&p, multiplicative);
            let (fitted, sse, state) = w.run(y, from, &start);
            let sigma = (sse / (n - from - k).max(1) as f64).sqrt();
            let (mean, std_error) = spread(&w, &state, n, h, sigma);
            let parameters = [t!("Peso del nivel (α)"), t!("Peso de la tendencia (β)"), t!("Peso de la estacionalidad (γ)")].into_iter().zip(p).collect();
            Projection { fitted, mean, std_error, df: None, parameters, count: k + k.min(2) + state.seasonal.len().saturating_sub(1) }
        }
    })
}

/// Centred moving average; with an even window the ends weigh half.
pub fn centred(y: &[f64], k: usize) -> Vec<f64> {
    let half = k / 2;
    let mut w = vec![1.0; 2 * half + 1];
    if k % 2 == 0 {
        w[0] = 0.5;
        w[2 * half] = 0.5;
    }
    weighted(y, &w)
}

/// Symmetric filter with an odd number of weights; NaN at the ends.
pub fn weighted(y: &[f64], w: &[f64]) -> Vec<f64> {
    let half = w.len() / 2;
    let total: f64 = w.iter().sum();
    (0..y.len()).map(|i| if i < half || i + half >= y.len() { f64::NAN } else { y[i - half..=i + half].iter().zip(w).map(|(y, w)| y * w).sum::<f64>() / total }).collect()
}

/// Mean of the last `k` values with the given weights, the newest last.
pub fn trailing(y: &[f64], w: &[f64]) -> Vec<f64> {
    let k = w.len();
    let total: f64 = w.iter().sum();
    (0..y.len()).map(|i| if i + 1 < k { f64::NAN } else { y[i + 1 - k..=i].iter().zip(w).map(|(y, w)| y * w).sum::<f64>() / total }).collect()
}

pub fn exponential(y: &[f64], alpha: f64) -> Vec<f64> {
    let mut s = y[0];
    y.iter()
        .map(|v| {
            s = alpha * v + (1.0 - alpha) * s;
            s
        })
        .collect()
}

pub fn medians(y: &[f64], k: usize) -> Vec<f64> {
    let half = k / 2;
    (0..y.len()).map(|i| if i < half || i + half >= y.len() { f64::NAN } else { stataxis_stats::descriptive::median(&y[i - half..=i + half]) }).collect()
}

/// Spencer's 15-point average, which leaves cubic trends unchanged.
pub const SPENCER: [f64; 15] = [-3.0, -6.0, -5.0, 3.0, 21.0, 46.0, 67.0, 74.0, 67.0, 46.0, 21.0, 3.0, -5.0, -6.0, -3.0];

/// Label of a classic method.
pub fn label(how: Classic) -> String {
    match how {
        Classic::Mean => t!("Media constante").into(),
        Classic::RandomWalk => t!("Paseo aleatorio").into(),
        Classic::Drift => t!("Paseo aleatorio con deriva").into(),
        Classic::SeasonalNaive(m) => tf!("Paseo aleatorio estacional ({})", m),
        Classic::Trend => t!("Tendencia lineal").into(),
        Classic::MovingAverage(k) => tf!("Media móvil de {}", k),
        Classic::Exponential => t!("Suavizado exponencial simple").into(),
        Classic::Holt => t!("Holt (nivel y tendencia)").into(),
        Classic::HoltWinters { period, multiplicative: false } => tf!("Holt-Winters aditivo ({})", period),
        Classic::HoltWinters { period, multiplicative: true } => tf!("Holt-Winters multiplicativo ({})", period),
    }
}
