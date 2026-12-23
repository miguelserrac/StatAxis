//! SARIMAX by exact Gaussian maximum likelihood.
//!
//! The differenced series follows a regression with ARMA errors. The ARMA part
//! is evaluated with a Kalman filter that also whitens the regressors, so the
//! regression coefficients and the variance are concentrated out and only the
//! ARMA parameters are optimised, always inside the stationary region.

use stataxis_core::t;
use crate::tsa::kpss;
use stataxis_core::{Result, RunContext, StatError};
use stataxis_stats::dist::{norm_quantile, norm_two_sided};
use stataxis_stats::linalg::{from_columns, from_rows, inverse_spd, least_squares};
use rayon::prelude::*;
use stataxis_stats::optimize::{nelder_mead, Minimum};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Order {
    pub p: usize,
    pub d: usize,
    pub q: usize,
    /// Orden autorregresivo estacional.
    #[serde(default)]
    pub sp: usize,
    /// Diferencias estacionales.
    #[serde(default)]
    pub sd: usize,
    /// Orden de media móvil estacional.
    #[serde(default)]
    pub sq: usize,
    /// Periodo estacional (0 o 1: sin estacionalidad).
    #[serde(default)]
    pub period: usize,
}

impl Order {
    pub fn label(&self) -> String {
        let base = format!("({},{},{})", self.p, self.d, self.q);
        if self.seasonal() {
            format!("SARIMA{base}({},{},{})[{}]", self.sp, self.sd, self.sq, self.period)
        } else {
            format!("ARIMA{base}")
        }
    }

    fn seasonal(&self) -> bool {
        self.period > 1 && self.sp + self.sd + self.sq > 0
    }

    fn arma(&self) -> usize {
        self.p + self.q + self.sp + self.sq
    }

    fn lost(&self) -> usize {
        self.d + self.sd * self.period
    }

    fn validate(&self) -> Result<()> {
        if self.p > 8 || self.q > 8 || self.sp > 3 || self.sq > 3 || self.d > 2 || self.sd > 1 {
            return Err(StatError::invalid(t!("Órdenes fuera de rango: p, q ≤ 8; P, Q ≤ 3; d ≤ 2; D ≤ 1.")));
        }
        if self.sp + self.sd + self.sq > 0 && self.period < 2 {
            return Err(StatError::invalid(t!("La parte estacional necesita un periodo mayor que 1.")));
        }
        if self.seasonal() && self.period > 60 {
            return Err(StatError::invalid(t!("SARIMA admite periodos de hasta 60 observaciones; para periodos largos usa MSTL + ETS.")));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Parameter {
    pub name: String,
    pub estimate: f64,
    pub std_error: f64,
    pub z: f64,
    pub p_value: f64,
}

#[derive(Debug, Clone)]
pub struct ArimaFit {
    pub order: Order,
    pub parameters: Vec<Parameter>,
    pub sigma2: f64,
    pub log_likelihood: f64,
    pub aic: f64,
    pub aicc: f64,
    pub bic: f64,
    /// Standardised one-step innovations of the differenced series.
    pub residuals: Vec<f64>,
    /// One-step fitted values; NaN for observations lost to differencing.
    pub fitted: Vec<f64>,
    y: Vec<f64>,
    exog: Vec<Vec<f64>>,
    beta: Vec<f64>,
    constant: f64,
    ar: Vec<f64>,
    ma: Vec<f64>,
    state: Vec<f64>,
    /// Some root is practically on the unit circle.
    edge: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ForecastPath {
    pub mean: Vec<f64>,
    pub std: Vec<f64>,
}

impl ForecastPath {
    pub fn interval(&self, level: f64) -> (Vec<f64>, Vec<f64>) {
        let z = norm_quantile(0.5 + level / 2.0);
        (
            self.mean.iter().zip(&self.std).map(|(m, s)| m - z * s).collect(),
            self.mean.iter().zip(&self.std).map(|(m, s)| m + z * s).collect(),
        )
    }
}

/// Maps unconstrained values to the coefficients of a stationary AR polynomial.
fn stationary(u: &[f64]) -> Vec<f64> {
    let mut phi: Vec<f64> = Vec::with_capacity(u.len());
    for v in u {
        // A root on the unit circle would send the value to infinity and the
        // search would follow it for ever: 1000 already means 0.9999995.
        let v = v.clamp(-1e3, 1e3);
        let r = v / (1.0 + v * v).sqrt();
        let prev = phi.clone();
        let m = prev.len();
        for (j, p) in phi.iter_mut().enumerate() {
            *p -= r * prev[m - 1 - j];
        }
        phi.push(r);
    }
    phi
}

/// Added to the criterion of the models that are the last resort.
const LAST: f64 = 1e9;

/// Whether some root is practically on the unit circle. Such models are
/// usually redundant (an AR and a MA factor that cancel out), so the
/// automatic choice only takes them when there is nothing else.
fn on_the_edge(u: &[f64]) -> bool {
    // Partial autocorrelation above 0.995.
    u.iter().any(|v| v.abs() > 10.0)
}

/// Step-down recursion: true when all partial autocorrelations are below one.
fn is_stationary(phi: &[f64]) -> bool {
    let mut a = phi.to_vec();
    while let Some(r) = a.pop() {
        if r.abs() >= 1.0 || r.is_nan() {
            return false;
        }
        let m = a.len();
        a = (0..m).map(|j| (a[j] + r * a[m - 1 - j]) / (1.0 - r * r)).collect();
    }
    true
}

/// Coefficients (without the leading one) of `(1 - Σ a B^i)(1 - Σ b B^{is})`.
fn expand(a: &[f64], b: &[f64], s: usize) -> Vec<f64> {
    let mut poly = vec![0.0; a.len() + b.len() * s + 1];
    let term = |v: &[f64], i: usize| if i == 0 { 1.0 } else { -v[i - 1] };
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            poly[i + j * s] += term(a, i) * term(b, j);
        }
    }
    poly[1..].iter().map(|c| -c).collect()
}

struct Arma {
    ar: Vec<f64>,
    ma: Vec<f64>,
}

/// Splits the natural parameters `[φ, θ, Φ, Θ]` into full lag polynomials.
fn arma(o: &Order, v: &[f64]) -> Arma {
    let (phi, rest) = v.split_at(o.p);
    let (theta, rest) = rest.split_at(o.q);
    let (sphi, stheta) = rest.split_at(o.sp);
    let s = o.period.max(1);
    let neg = |x: &[f64]| x.iter().map(|t| -t).collect::<Vec<_>>();
    Arma {
        ar: expand(phi, sphi, s),
        ma: neg(&expand(&neg(theta), &neg(stheta), s)),
    }
}

fn natural(o: &Order, u: &[f64]) -> Vec<f64> {
    let (phi, rest) = u.split_at(o.p);
    let (theta, rest) = rest.split_at(o.q);
    let (sphi, stheta) = rest.split_at(o.sp);
    let mut out = stationary(phi);
    out.extend(stationary(theta).iter().map(|t| -t));
    out.extend(stationary(sphi));
    out.extend(stationary(stheta).iter().map(|t| -t));
    out
}

struct Filtered {
    /// Whitened columns.
    white: Vec<Vec<f64>>,
    /// Raw innovations of every column.
    innovations: Vec<Vec<f64>>,
    log_det: f64,
    states: Vec<Vec<f64>>,
}

/// Runs the Kalman filter of a unit-variance ARMA process over the columns.
fn filter(m: &Arma, cols: &[&[f64]]) -> Option<Filtered> {
    let r = m.ar.len().max(m.ma.len() + 1);
    let n = cols[0].len();
    let phi = |i: usize| m.ar.get(i).copied().unwrap_or(0.0);
    let load = |i: usize| if i == 0 { 1.0 } else { m.ma.get(i - 1).copied().unwrap_or(0.0) };
    let rr: Vec<f64> = (0..r).map(load).collect();
    let mut p = initial_covariance(&(0..r).map(phi).collect::<Vec<_>>(), &rr)?;
    let mut states = vec![vec![0.0; r]; cols.len()];
    let mut white = vec![Vec::with_capacity(n); cols.len()];
    let mut innovations = white.clone();
    let mut log_det = 0.0;
    let mut gain = vec![0.0; r];
    let mut next = vec![0.0; r * r];
    let mut tp = vec![0.0; r * r];
    let mut f = 1.0;
    let mut steady = false;
    let mut scratch = vec![0.0; r];
    for t in 0..n {
        if !steady {
            f = p[0];
            if !(f > 0.0 && f.is_finite()) {
                return None;
            }
            // TP, exploiting the companion structure of T.
            for i in 0..r {
                for j in 0..r {
                    tp[i * r + j] = phi(i) * p[j] + if i + 1 < r { p[(i + 1) * r + j] } else { 0.0 };
                }
            }
            for i in 0..r {
                gain[i] = tp[i * r] / f;
            }
        }
        log_det += f.ln();
        let sf = f.sqrt();
        for (c, col) in cols.iter().enumerate() {
            let a = &mut states[c];
            let v = col[t] - a[0];
            innovations[c].push(v);
            white[c].push(v / sf);
            for i in 0..r {
                scratch[i] = phi(i) * a[0] + if i + 1 < r { a[i + 1] } else { 0.0 } + gain[i] * v;
            }
            a.copy_from_slice(&scratch);
        }
        if !steady {
            let mut delta: f64 = 0.0;
            for i in 0..r {
                for j in 0..=i {
                    let v = tp[i * r] * phi(j) + if j + 1 < r { tp[i * r + j + 1] } else { 0.0 } + rr[i] * rr[j]
                        - gain[i] * gain[j] * f;
                    delta = delta.max((v - p[i * r + j]).abs());
                    next[i * r + j] = v;
                    next[j * r + i] = v;
                }
            }
            std::mem::swap(&mut p, &mut next);
            steady = delta < 1e-13;
        }
    }
    Some(Filtered { white, innovations, log_det, states })
}

/// Stationary state covariance solving `P = T P T' + R R'` by doubling.
fn initial_covariance(phi: &[f64], rr: &[f64]) -> Option<Vec<f64>> {
    let r = phi.len();
    let mut a = vec![0.0; r * r];
    for i in 0..r {
        a[i * r] = phi[i];
        if i + 1 < r {
            a[i * r + i + 1] += 1.0;
        }
    }
    let mut v: Vec<f64> = (0..r * r).map(|k| rr[k / r] * rr[k % r]).collect();
    let mul = |x: &[f64], y: &[f64], transpose: bool| {
        let mut out = vec![0.0; r * r];
        for i in 0..r {
            for k in 0..r {
                let xv = x[i * r + k];
                if xv == 0.0 {
                    continue;
                }
                for j in 0..r {
                    out[i * r + j] += xv * if transpose { y[j * r + k] } else { y[k * r + j] };
                }
            }
        }
        out
    };
    for _ in 0..60 {
        let add = mul(&mul(&a, &v, false), &a, true);
        let mut big: f64 = 0.0;
        for (x, d) in v.iter_mut().zip(&add) {
            *x += d;
            big = big.max(d.abs());
        }
        if !v[0].is_finite() || v[0] > 1e14 {
            return None;
        }
        if big < 1e-14 * v[0] {
            return Some(v);
        }
        a = mul(&a, &a, false);
    }
    None
}

/// Coefficients `c` with `Δ y_t = y_t - Σ c_i y_{t-i}`.
fn difference_poly(o: &Order) -> Vec<f64> {
    let mut poly = vec![1.0];
    let mut multiply = |lag: usize| {
        let mut out = vec![0.0; poly.len() + lag];
        for (i, c) in poly.iter().enumerate() {
            out[i] += c;
            out[i + lag] -= c;
        }
        poly = out;
    };
    (0..o.d).for_each(|_| multiply(1));
    (0..o.sd).for_each(|_| multiply(o.period));
    poly[1..].iter().map(|c| -c).collect()
}

fn difference(y: &[f64], poly: &[f64]) -> Vec<f64> {
    (poly.len()..y.len())
        .map(|t| y[t] - poly.iter().enumerate().map(|(i, c)| c * y[t - 1 - i]).sum::<f64>())
        .collect()
}

struct Evaluation {
    log_likelihood: f64,
    sigma2: f64,
    beta: Vec<f64>,
    beta_cov: Option<faer::Mat<f64>>,
    filtered: Filtered,
}

fn evaluate(o: &Order, v: &[f64], cols: &[&[f64]]) -> Option<Evaluation> {
    let f = filter(&arma(o, v), cols)?;
    let n = cols[0].len() as f64;
    let (beta, cov) = if cols.len() > 1 {
        let x = from_columns(&f.white[1..]);
        let (b, inv) = least_squares(x.as_ref(), &f.white[0], t!("los regresores de ARIMAX")).ok()?;
        (b, Some(inv))
    } else {
        (vec![], None)
    };
    let sse: f64 = (0..cols[0].len())
        .map(|t| (f.white[0][t] - beta.iter().zip(&f.white[1..]).map(|(b, x)| b * x[t]).sum::<f64>()).powi(2))
        .sum();
    let s2 = sse / n;
    let ll = -0.5 * (n * ((2.0 * std::f64::consts::PI * s2).ln() + 1.0) + f.log_det);
    ll.is_finite().then_some(Evaluation {
        log_likelihood: ll,
        sigma2: s2,
        beta,
        beta_cov: cov,
        filtered: f,
    })
}

/// Fits the model. A constant is estimated when there is no differencing, or
/// a drift when there is exactly one difference and `drift` is requested.
pub fn fit(y: &[f64], exog: &[Vec<f64>], exog_names: &[String], order: Order, drift: bool, ctx: &RunContext) -> Result<ArimaFit> {
    fit_with(y, exog, exog_names, order, drift, 3_000, true, ctx)
}

/// Differenced series and regressors of a model.
struct Prepared {
    w: Vec<f64>,
    regressors: Vec<Vec<f64>>,
    has_constant: bool,
    /// Estimated coefficients, without the variance.
    k: usize,
}

impl Prepared {
    fn new(y: &[f64], exog: &[Vec<f64>], order: &Order, drift: bool) -> Result<Self> {
        order.validate()?;
        let n = y.len();
        let has_constant = order.d + order.sd == 0 || (drift && order.d + order.sd == 1);
        let k = order.arma() + exog.len() + usize::from(has_constant);
        let needed = order.lost() + (3 * k + 5).max(if order.seasonal() { 2 * order.period } else { 0 });
        if n < needed {
            return Err(StatError::insufficient(order.label(), needed, n));
        }
        let poly = difference_poly(order);
        let w = difference(y, &poly);
        let spread = stataxis_stats::descriptive::variance(&w);
        if spread <= 0.0 || spread.is_nan() {
            return Err(StatError::invalid(t!("La serie es constante tras diferenciar: no hay nada que modelizar.")));
        }
        let mut regressors: Vec<Vec<f64>> = Vec::new();
        if has_constant {
            regressors.push(vec![1.0; w.len()]);
        }
        for x in exog {
            regressors.push(difference(x, &poly));
        }
        if !regressors.is_empty() {
            // Fails early, with a clear message, when the regressors are collinear.
            least_squares(from_columns(&regressors).as_ref(), &w, t!("los regresores de ARIMAX"))?;
        }
        Ok(Self { w, regressors, has_constant, k })
    }

    fn columns(&self) -> Vec<&[f64]> {
        std::iter::once(self.w.as_slice()).chain(self.regressors.iter().map(Vec::as_slice)).collect()
    }

    fn aicc(&self, log_likelihood: f64) -> f64 {
        let (n, count) = (self.w.len() as f64, (self.k + 1) as f64);
        -2.0 * log_likelihood + 2.0 * count + 2.0 * count * (count + 1.0) / (n - count - 1.0).max(1.0)
    }

    /// Maximises the conditional likelihood, which starts the recursion at
    /// zero and is far cheaper than the exact one.
    fn conditional(&self, order: &Order, ctx: &RunContext) -> Option<Minimum> {
        let cols = self.columns();
        let m = order.arma();
        let objective = |u: &[f64]| {
            if ctx.cancel.is_cancelled() {
                return f64::INFINITY;
            }
            conditional_likelihood(&arma(order, &natural(order, u)), &cols).map_or(f64::INFINITY, |l| -l / self.w.len() as f64)
        };
        // AR terms start positive and MA terms negative in the second attempt.
        let starts: &[f64] = if m == 0 { &[0.0] } else { &[0.05, 0.6] };
        let runs: Vec<Minimum> = starts.par_iter().map(|s| nelder_mead(objective, &vec![*s; m], &vec![0.4; m], 400, 1e-9)).collect();
        runs.into_iter().filter(|r| r.value.is_finite()).reduce(|a, b| if b.value < a.value - 1e-9 { b } else { a })
    }
}

/// Gaussian likelihood with every value before the sample set to zero.
fn conditional_likelihood(m: &Arma, cols: &[&[f64]]) -> Option<f64> {
    let lags = |c: &[f64]| c.iter().enumerate().filter(|(_, v)| **v != 0.0).map(|(i, v)| (i + 1, *v)).collect::<Vec<_>>();
    let (ar, ma) = (lags(&m.ar), lags(&m.ma));
    let n = cols[0].len();
    let filtered: Vec<Vec<f64>> = cols
        .iter()
        .map(|x| {
            let mut e = vec![0.0; n];
            for t in 0..n {
                let mut v = x[t];
                for (i, c) in ar.iter().take_while(|(i, _)| *i <= t) {
                    v -= c * x[t - i];
                }
                for (i, c) in ma.iter().take_while(|(i, _)| *i <= t) {
                    v -= c * e[t - i];
                }
                e[t] = v;
            }
            e
        })
        .collect();
    let beta = if cols.len() > 1 { least_squares(from_columns(&filtered[1..]).as_ref(), &filtered[0], t!("los regresores de ARIMAX")).ok()?.0 } else { vec![] };
    let sse: f64 = (0..n).map(|t| (filtered[0][t] - beta.iter().zip(&filtered[1..]).map(|(b, x)| b * x[t]).sum::<f64>()).powi(2)).sum();
    let l = -0.5 * n as f64 * ((2.0 * std::f64::consts::PI * sse / n as f64).ln() + 1.0);
    l.is_finite().then_some(l)
}

#[allow(clippy::too_many_arguments)]
fn fit_with(
    y: &[f64],
    exog: &[Vec<f64>],
    exog_names: &[String],
    order: Order,
    drift: bool,
    max_iter: usize,
    errors: bool,
    ctx: &RunContext,
) -> Result<ArimaFit> {
    let prepared = Prepared::new(y, exog, &order, drift)?;
    let cols = prepared.columns();
    let Prepared { w, has_constant, k, .. } = &prepared;
    let (has_constant, k) = (*has_constant, *k);
    let m = order.arma();
    let objective = |u: &[f64]| {
        if ctx.cancel.is_cancelled() {
            return f64::INFINITY;
        }
        evaluate(&order, &natural(&order, u), &cols).map_or(f64::INFINITY, |e| -e.log_likelihood / w.len() as f64)
    };
    let from = |start: &[f64], step: f64| nelder_mead(objective, start, &vec![step; m], max_iter, 1e-10);
    // The conditional estimate is a good starting point for the exact one.
    let best = prepared.conditional(&order, ctx).map(|c| from(&c.x, 0.15)).filter(|r| r.value.is_finite()).unwrap_or_else(|| from(&vec![0.05; m], 0.4));
    ctx.check()?;
    if !best.value.is_finite() {
        return Err(StatError::NotConverged(order.label()));
    }
    let u = best.x;
    let edge = on_the_edge(&u);
    let v = natural(&order, &u);
    let e = evaluate(&order, &v, &cols).ok_or_else(|| StatError::NotConverged(order.label()))?;
    let nw = w.len() as f64;
    let count = (k + 1) as f64;
    let aic = -2.0 * e.log_likelihood + 2.0 * count;

    let mut names: Vec<String> = Vec::new();
    names.extend((1..=order.p).map(|i| format!("ar{i}")));
    names.extend((1..=order.q).map(|i| format!("ma{i}")));
    names.extend((1..=order.sp).map(|i| format!("sar{i}")));
    names.extend((1..=order.sq).map(|i| format!("sma{i}")));
    let se = if errors { standard_errors(&order, &v, &cols) } else { vec![f64::NAN; m] };
    let mut parameters: Vec<(String, f64, f64)> = names.into_iter().zip(v.iter().zip(&se)).map(|(n, (v, s))| (n, *v, *s)).collect();
    let mut reg_names = Vec::new();
    if has_constant {
        reg_names.push(if order.d + order.sd == 0 { "media" } else { "deriva" }.to_string());
    }
    reg_names.extend(exog_names.iter().cloned());
    for (j, (name, b)) in reg_names.into_iter().zip(&e.beta).enumerate() {
        let s = e.beta_cov.as_ref().map_or(f64::NAN, |c| (c[(j, j)] * e.sigma2).sqrt());
        parameters.push((name, *b, s));
    }
    let combine = |c: &[Vec<f64>], i: usize| c[0][i] - e.beta.iter().zip(&c[1..]).map(|(b, x)| b * x[i]).sum::<f64>();
    let innovations: Vec<f64> = (0..w.len()).map(|i| combine(&e.filtered.innovations, i)).collect();
    let mut fitted = vec![f64::NAN; order.lost()];
    fitted.extend(innovations.iter().zip(&y[order.lost()..]).map(|(v, y)| y - v));
    let model = arma(&order, &v);
    let state = (0..e.filtered.states[0].len()).map(|i| combine(&e.filtered.states, i)).collect();
    let constant = if has_constant { e.beta[0] } else { 0.0 };
    Ok(ArimaFit {
        order,
        parameters: parameters
            .into_iter()
            .map(|(name, estimate, std_error)| Parameter {
                name,
                estimate,
                std_error,
                z: estimate / std_error,
                p_value: norm_two_sided(estimate / std_error),
            })
            .collect(),
        sigma2: e.sigma2,
        log_likelihood: e.log_likelihood,
        aic,
        aicc: prepared.aicc(e.log_likelihood),
        bic: -2.0 * e.log_likelihood + count * nw.ln(),
        residuals: (0..w.len()).map(|i| combine(&e.filtered.white, i)).collect(),
        fitted,
        y: y.to_vec(),
        exog: exog.to_vec(),
        beta: e.beta[usize::from(has_constant)..].to_vec(),
        constant,
        ar: model.ar,
        ma: model.ma,
        state,
        edge,
    })
}

/// Standard errors from the numerical Hessian of the profile likelihood.
fn standard_errors(o: &Order, v: &[f64], cols: &[&[f64]]) -> Vec<f64> {
    let m = v.len();
    if m == 0 {
        return vec![];
    }
    let h: Vec<f64> = v.iter().map(|x| 1e-3 * x.abs().max(0.1)).collect();
    let f = |d: &[(usize, f64)]| {
        let mut x = v.to_vec();
        for (i, s) in d {
            x[*i] += s * h[*i];
        }
        let a = arma(o, &x);
        if !is_stationary(&a.ar) {
            return f64::NAN;
        }
        evaluate(o, &x, cols).map_or(f64::NAN, |e| -e.log_likelihood)
    };
    let mut hess = vec![vec![0.0; m]; m];
    let f0 = f(&[]);
    for i in 0..m {
        hess[i][i] = (f(&[(i, 1.0)]) - 2.0 * f0 + f(&[(i, -1.0)])) / (h[i] * h[i]);
        for j in 0..i {
            let c = f(&[(i, 1.0), (j, 1.0)]) - f(&[(i, 1.0), (j, -1.0)]) - f(&[(i, -1.0), (j, 1.0)]) + f(&[(i, -1.0), (j, -1.0)]);
            hess[i][j] = c / (4.0 * h[i] * h[j]);
            hess[j][i] = hess[i][j];
        }
    }
    match inverse_spd(from_rows(&hess).as_ref(), t!("la matriz de información")) {
        Ok(inv) => (0..m).map(|i| inv[(i, i)].sqrt()).collect(),
        Err(_) => vec![f64::NAN; m],
    }
}

impl ArimaFit {
    /// Point forecasts and standard errors. `future` holds one column per
    /// exogenous variable with at least `horizon` values.
    pub fn forecast(&self, horizon: usize, future: &[Vec<f64>]) -> Result<ForecastPath> {
        if future.len() != self.exog.len() || future.iter().any(|f| f.len() < horizon) {
            return Err(StatError::invalid(t!("Faltan valores futuros de las variables exógenas para todo el horizonte.")));
        }
        let poly = difference_poly(&self.order);
        let r = self.state.len();
        let mut a = self.state.clone();
        let mut y = self.y.clone();
        let mut x: Vec<Vec<f64>> = self.exog.clone();
        for (x, f) in x.iter_mut().zip(future) {
            x.extend_from_slice(&f[..horizon]);
        }
        let n = self.y.len();
        for h in 0..horizon {
            let t = n + h;
            let reg: f64 = self
                .beta
                .iter()
                .zip(&x)
                .map(|(b, x)| b * (x[t] - poly.iter().enumerate().map(|(i, c)| c * x[t - 1 - i]).sum::<f64>()))
                .sum();
            let past: f64 = poly.iter().enumerate().map(|(i, c)| c * y[t - 1 - i]).sum();
            y.push(past + self.constant + reg + a[0]);
            a = (0..r)
                .map(|i| self.ar.get(i).copied().unwrap_or(0.0) * a[0] + a.get(i + 1).copied().unwrap_or(0.0))
                .collect();
        }
        // Psi weights of the integrated process.
        let full = expand(&self.ar, &poly, 1);
        let mut psi = vec![1.0];
        for j in 1..horizon.max(1) {
            let mut v = self.ma.get(j - 1).copied().unwrap_or(0.0);
            for i in 1..=j.min(full.len()) {
                v += full[i - 1] * psi[j - i];
            }
            psi.push(v);
        }
        let mut acc = 0.0;
        let std = (0..horizon)
            .map(|h| {
                acc += psi[h] * psi[h];
                (self.sigma2 * acc).sqrt()
            })
            .collect();
        Ok(ForecastPath { mean: y.split_off(n), std })
    }
}

/// Automatic order selection: differences by KPSS and seasonal strength, then
/// a stepwise search over the ARMA orders minimising AICc.
pub fn auto(y: &[f64], exog: &[Vec<f64>], names: &[String], period: usize, seasonal_strength: f64, ctx: &RunContext) -> Result<ArimaFit> {
    let seasonal = period > 1 && period <= 60 && y.len() >= 3 * period;
    let sd = usize::from(seasonal && seasonal_strength > 0.64);
    let mut base = Order { sd, period: if seasonal { period } else { 0 }, ..Order::default() };
    let mut w = difference(y, &difference_poly(&base));
    while base.d < 2 && w.len() > 20 && kpss(&w, false).is_ok_and(|k| k.p_value < 0.05) {
        base.d += 1;
        w = difference(y, &difference_poly(&base));
    }
    let drift = base.d + base.sd == 1;
    let mut scores: Vec<(Order, f64)> = Vec::new();
    let mut last_error = None;
    // Every group of candidates is scored in parallel and compared in order,
    // so the outcome does not depend on the number of threads.
    let mut score = |candidates: Vec<Order>, scores: &mut Vec<(Order, f64)>| -> Result<()> {
        let mut new: Vec<Order> = Vec::new();
        for o in candidates {
            if o.p <= 4 && o.q <= 4 && o.sp <= 2 && o.sq <= 2 && !new.contains(&o) && !scores.iter().any(|(t, _)| *t == o) {
                new.push(o);
            }
        }
        let found: Vec<Result<f64>> = new
            .par_iter()
            .map(|o| {
                let p = Prepared::new(y, exog, o, drift)?;
                let r = p.conditional(o, ctx).ok_or_else(|| StatError::NotConverged(o.label()))?;
                Ok(p.aicc(-r.value * p.w.len() as f64) + if on_the_edge(&r.x) { LAST } else { 0.0 })
            })
            .collect();
        ctx.check()?;
        for (o, r) in new.into_iter().zip(found) {
            match r {
                Ok(v) => scores.push((o, v)),
                Err(e) => last_error = Some(e),
            }
        }
        scores.sort_by(|a, b| a.1.total_cmp(&b.1));
        Ok(())
    };
    let s = usize::from(seasonal);
    score([(0, 0, 0, 0), (1, 0, s, 0), (0, 1, 0, s), (2, 2, s, s)].map(|(p, q, sp, sq)| Order { p, q, sp, sq, ..base }).to_vec(), &mut scores)?;
    for _ in 0..12 {
        let Some((c, value)) = scores.first().copied() else { break };
        let mut moves = vec![(1i32, 0i32, 0i32, 0i32), (-1, 0, 0, 0), (0, 1, 0, 0), (0, -1, 0, 0), (1, 1, 0, 0), (-1, -1, 0, 0)];
        if seasonal {
            moves.extend([(0, 0, 1, 0), (0, 0, -1, 0), (0, 0, 0, 1), (0, 0, 0, -1)]);
        }
        let shift = |v: usize, d: i32| usize::try_from(v as i32 + d).ok();
        let near = moves.into_iter().filter_map(|(a, b, sa, sb)| Some(Order { p: shift(c.p, a)?, q: shift(c.q, b)?, sp: shift(c.sp, sa)?, sq: shift(c.sq, sb)?, ..c }));
        score(near.collect(), &mut scores)?;
        if scores[0].1 >= value - 1e-6 {
            break;
        }
    }
    // The finalists are compared with the exact likelihood.
    let finalists: Vec<Result<ArimaFit>> = scores.par_iter().take(4).map(|(o, _)| fit_with(y, exog, names, *o, drift, 300, false, ctx)).collect();
    ctx.check()?;
    let rank = |f: &ArimaFit| f.aicc + if f.edge { LAST } else { 0.0 };
    let mut best: Option<ArimaFit> = None;
    for f in finalists {
        match f {
            Ok(f) if f.aicc.is_finite() && best.as_ref().is_none_or(|b| rank(&f) < rank(b) - 1e-6) => best = Some(f),
            Ok(_) => {}
            Err(e) => last_error = Some(e),
        }
    }
    let order = best.map(|b| b.order).ok_or_else(|| last_error.unwrap_or_else(|| StatError::NotConverged(t!("la selección automática de ARIMA").into())))?;
    fit(y, exog, names, order, drift, ctx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stataxis_core::rng::{open_uniform, seeded_rng};

    fn noise(n: usize, stream: u64) -> Vec<f64> {
        let mut r = seeded_rng(42, stream);
        (0..n).map(|_| norm_quantile(open_uniform(&mut r))).collect()
    }

    fn simulate(ar: &[f64], ma: &[f64], n: usize, stream: u64) -> Vec<f64> {
        let e = noise(n + 200, stream);
        let mut y: Vec<f64> = vec![0.0; n + 200];
        for t in 0..y.len() {
            y[t] = e[t]
                + ar.iter().enumerate().filter(|(i, _)| t > *i).map(|(i, a)| a * y[t - 1 - i]).sum::<f64>()
                + ma.iter().enumerate().filter(|(i, _)| t > *i).map(|(i, a)| a * e[t - 1 - i]).sum::<f64>();
        }
        y.split_off(200)
    }

    fn value(f: &ArimaFit, name: &str) -> f64 {
        f.parameters.iter().find(|p| p.name == name).unwrap().estimate
    }

    #[test]
    fn recovers_arma_parameters() {
        let y: Vec<f64> = simulate(&[0.6], &[0.4], 3_000, 1).iter().map(|v| v + 10.0).collect();
        let f = fit(&y, &[], &[], Order { p: 1, q: 1, ..Order::default() }, false, &RunContext::default()).unwrap();
        assert!((value(&f, "ar1") - 0.6).abs() < 0.05 && (value(&f, "ma1") - 0.4).abs() < 0.05);
        assert!((value(&f, "media") - 10.0).abs() < 0.25 && (f.sigma2 - 1.0).abs() < 0.06);
        assert!(f.parameters.iter().all(|p| p.std_error > 0.0 && p.std_error < 0.1));
        // Long forecasts converge to the mean and to the process variance.
        let p = f.forecast(200, &[]).unwrap();
        assert!((p.mean[199] - value(&f, "media")).abs() < 1e-6);
        let (a, m) = (value(&f, "ar1"), value(&f, "ma1"));
        let var = f.sigma2 * (1.0 + 2.0 * a * m + m * m) / (1.0 - a * a);
        assert!((p.std[199].powi(2) - var).abs() < 1e-6 * var);
    }

    #[test]
    fn exact_likelihood_matches_the_multivariate_normal() {
        // AR(1) of length 3: log-density computed from the covariance matrix.
        let phi: f64 = 0.5;
        let w = [0.3, -1.1, 0.8];
        let o = Order { p: 1, ..Order::default() };
        let f = filter(&arma(&o, &[phi]), &[&w]).unwrap();
        let quad: f64 = f.white[0].iter().map(|v| v * v).sum();
        let expect_quad = w[0] * w[0] * (1.0 - phi * phi) + (w[1] - phi * w[0]).powi(2) + (w[2] - phi * w[1]).powi(2);
        assert!((quad - expect_quad).abs() < 1e-12);
        assert!((f.log_det + (1.0 - phi * phi).ln()).abs() < 1e-12);
    }

    #[test]
    fn random_walk_forecast_grows_like_sqrt_h() {
        let mut acc = 0.0;
        let y: Vec<f64> = noise(300, 2).iter().map(|e| { acc += e; acc }).collect();
        let f = fit(&y, &[], &[], Order { d: 1, ..Order::default() }, false, &RunContext::default()).unwrap();
        let p = f.forecast(4, &[]).unwrap();
        assert!(p.mean.iter().all(|m| (m - y[299]).abs() < 1e-12));
        assert!((p.std[3] / p.std[0] - 2.0).abs() < 1e-12);
    }

    #[test]
    fn seasonal_and_exogenous_terms() {
        let e = noise(480, 3);
        let x: Vec<f64> = noise(492, 4);
        let y: Vec<f64> = (0..480)
            .map(|t| 0.05 * t as f64 + 10.0 * (t as f64 / 12.0 * std::f64::consts::TAU).sin() + 3.0 * x[t] + e[t])
            .collect();
        let o = Order { q: 1, sd: 1, sq: 1, period: 12, ..Order::default() };
        let f = fit(&y, &[x[..480].to_vec()], &["x".into()], o, true, &RunContext::default()).unwrap();
        assert!((value(&f, "x") - 3.0).abs() < 0.2);
        assert!((value(&f, "deriva") - 0.6).abs() < 0.1);
        let p = f.forecast(12, &[x[480..].to_vec()]).unwrap();
        for h in 0..12 {
            let t = (480 + h) as f64;
            let truth = 0.05 * t + 10.0 * (t / 12.0 * std::f64::consts::TAU).sin() + 3.0 * x[480 + h];
            assert!((p.mean[h] - truth).abs() < 1.5, "h={h}");
        }
        assert!(f.forecast(12, &[]).is_err());
    }

    #[test]
    fn automatic_selection() {
        let y = simulate(&[0.75], &[], 400, 5);
        let f = auto(&y, &[], &[], 1, 0.0, &RunContext::default()).unwrap();
        assert_eq!(f.order.d, 0);
        assert!(f.order.p + f.order.q <= 3 && f.order.p + f.order.q >= 1, "{:?}", f.order);
    }

    #[test]
    fn helpers() {
        assert!(is_stationary(&stationary(&[3.0, -2.0, 0.5])));
        assert!(!is_stationary(&[1.1]) && !is_stationary(&[0.5, 0.6]));
        // (1 - 0.5B)(1 - 0.2B²) = 1 - 0.5B - 0.2B² + 0.1B³
        let e = expand(&[0.5], &[0.2], 2);
        assert!(e.iter().zip([0.5, 0.2, -0.1]).all(|(a, b)| (a - b).abs() < 1e-15));
        let bad = Order { sp: 1, ..Order::default() };
        assert!(fit(&noise(100, 6), &[], &[], bad, false, &RunContext::default()).is_err());
        assert!(fit(&[1.0; 100], &[], &[], Order::default(), false, &RunContext::default()).is_err());
    }
}
