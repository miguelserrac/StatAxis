//! Several series at once: vector autoregressions and Johansen's test.

use faer::Mat;
use stataxis_core::{t, tf, Result, StatError};
use stataxis_stats::dist::{chi2_sf, f_sf};
use stataxis_stats::linalg::{cholesky, eigen_symmetric, from_columns, inverse_spd, least_squares, solve_spd};

/// Vector autoregression with a constant, fitted equation by equation.
#[derive(Debug, Clone)]
pub struct Var {
    pub lags: usize,
    /// Rows used.
    pub n: usize,
    /// One row per regressor (constant, then every series at lag 1, 2…) and
    /// one column per equation.
    pub coefficients: Mat<f64>,
    pub std_errors: Mat<f64>,
    pub residuals: Vec<Vec<f64>>,
    /// Residual covariance with the degrees of freedom removed.
    pub sigma: Mat<f64>,
    pub log_likelihood: f64,
    pub aic: f64,
    pub bic: f64,
    pub hqic: f64,
    inverse: Mat<f64>,
    tail: Vec<Vec<f64>>,
}

fn log_det(a: &Mat<f64>) -> Result<f64> {
    let l = cholesky(a.as_ref(), t!("la covarianza de los residuos"))?;
    Ok((0..a.nrows()).map(|i| 2.0 * l[(i, i)].ln()).sum())
}

impl Var {
    /// Fits the model leaving the first `skip` rows out (at least `lags`).
    pub fn fit(y: &[Vec<f64>], lags: usize, skip: usize) -> Result<Self> {
        let (k, total) = (y.len(), y[0].len());
        let skip = skip.max(lags);
        let m = 1 + k * lags;
        if total < skip + m + k + 2 {
            return Err(StatError::insufficient(tf!("un modelo VAR de {} series con retardos hasta el {}", k, lags), skip + m + k + 2, total));
        }
        let n = total - skip;
        let mut cols = vec![vec![1.0; n]];
        for l in 1..=lags {
            cols.extend(y.iter().map(|s| s[skip - l..total - l].to_vec()));
        }
        let x = from_columns(&cols);
        let target = Mat::from_fn(n, k, |i, j| y[j][skip + i]);
        let mut coefficients = Mat::<f64>::zeros(m, k);
        let mut inverse = Mat::<f64>::zeros(m, m);
        for e in 0..k {
            let (b, inv) = least_squares(x.as_ref(), &target.col_as_slice(e)[..n], t!("el modelo VAR"))?;
            b.iter().enumerate().for_each(|(a, v)| coefficients[(a, e)] = *v);
            inverse = inv;
        }
        let e = &target - &x * &coefficients;
        let ml = Mat::from_fn(k, k, |a, b| (0..n).map(|i| e[(i, a)] * e[(i, b)]).sum::<f64>() / n as f64);
        let nf = n as f64;
        let sigma = Mat::from_fn(k, k, |a, b| ml[(a, b)] * nf / (n - m) as f64);
        let ld = log_det(&ml)?;
        let (kf, free) = (k as f64, (k * m) as f64);
        Ok(Self {
            lags,
            n,
            std_errors: Mat::from_fn(m, k, |a, j| (inverse[(a, a)] * sigma[(j, j)]).sqrt()),
            coefficients,
            residuals: (0..k).map(|j| (0..n).map(|i| e[(i, j)]).collect()).collect(),
            sigma,
            log_likelihood: -nf / 2.0 * (kf * (1.0 + (2.0 * std::f64::consts::PI).ln()) + ld),
            aic: ld + 2.0 * free / nf,
            bic: ld + nf.ln() * free / nf,
            hqic: ld + 2.0 * nf.ln().ln() * free / nf,
            inverse,
            tail: y.iter().map(|s| s[total - lags..].to_vec()).collect(),
        })
    }

    fn k(&self) -> usize {
        self.sigma.nrows()
    }

    pub fn df_residual(&self) -> f64 {
        (self.n - self.coefficients.nrows()) as f64
    }

    fn lag(&self, b: &Mat<f64>, l: usize) -> Mat<f64> {
        let k = self.k();
        Mat::from_fn(k, k, |i, j| b[(1 + (l - 1) * k + j, i)])
    }

    /// Effect of a unit shock on every series after 0..=h periods.
    fn moving_average(&self, b: &Mat<f64>, h: usize) -> Vec<Mat<f64>> {
        let a: Vec<Mat<f64>> = (1..=self.lags).map(|l| self.lag(b, l)).collect();
        let mut psi = vec![Mat::<f64>::identity(self.k(), self.k())];
        for i in 1..=h {
            let mut m = Mat::<f64>::zeros(self.k(), self.k());
            for l in 1..=self.lags.min(i) {
                m += &psi[i - l] * &a[l - 1];
            }
            psi.push(m);
        }
        psi
    }

    fn orthogonal(&self, b: &Mat<f64>, sigma: &Mat<f64>, h: usize) -> Result<Vec<Mat<f64>>> {
        let p = cholesky(sigma.as_ref(), t!("la covarianza de los residuos"))?;
        Ok(self.moving_average(b, h).iter().map(|m| m * &p).collect())
    }

    /// Orthogonalised impulse responses: entry `(i, j)` of period `h` is the
    /// response of series `i` to a shock of one standard deviation in `j`.
    pub fn impulse(&self, h: usize) -> Result<Vec<Mat<f64>>> {
        self.orthogonal(&self.coefficients, &self.sigma, h)
    }

    /// Asymptotic standard errors of the impulse responses (delta method).
    pub fn impulse_errors(&self, h: usize) -> Result<Vec<Mat<f64>>> {
        let (k, m) = (self.k(), self.coefficients.nrows());
        let central = |b: [&Mat<f64>; 2], s: [&Mat<f64>; 2], step: f64| -> Result<Vec<Mat<f64>>> {
            let (up, down) = (self.orthogonal(b[0], s[0], h)?, self.orthogonal(b[1], s[1], h)?);
            Ok(up.iter().zip(&down).map(|(u, d)| Mat::from_fn(k, k, |i, j| (u[(i, j)] - d[(i, j)]) / (2.0 * step))).collect())
        };
        let mut variance = vec![Mat::<f64>::zeros(k, k); h + 1];
        let mut add = |g: &[Vec<Mat<f64>>], cov: &dyn Fn(usize, usize) -> f64| {
            for (t, v) in variance.iter_mut().enumerate() {
                for a in 0..g.len() {
                    for b in 0..=a {
                        let c = cov(a, b) * if a == b { 1.0 } else { 2.0 };
                        for i in 0..k {
                            for j in 0..k {
                                v[(i, j)] += c * g[a][t][(i, j)] * g[b][t][(i, j)];
                            }
                        }
                    }
                }
            }
        };
        // Coefficients of the lags (the constant has no effect).
        let mut slopes = Vec::with_capacity((m - 1) * k);
        for e in 0..k {
            for r in 1..m {
                let step = 1e-4 * self.std_errors[(r, e)].max(1e-300);
                let (mut up, mut down) = (self.coefficients.clone(), self.coefficients.clone());
                up[(r, e)] += step;
                down[(r, e)] -= step;
                slopes.push(central([&up, &down], [&self.sigma, &self.sigma], step)?);
            }
        }
        add(&slopes, &|a, b| self.inverse[(a % (m - 1) + 1, b % (m - 1) + 1)] * self.sigma[(a / (m - 1), b / (m - 1))]);
        // Residual covariances.
        let pairs: Vec<(usize, usize)> = (0..k).flat_map(|i| (0..=i).map(move |j| (i, j))).collect();
        let mut slopes = Vec::with_capacity(pairs.len());
        for (i, j) in &pairs {
            let step = 1e-5 * (self.sigma[(*i, *i)] * self.sigma[(*j, *j)]).sqrt();
            let (mut up, mut down) = (self.sigma.clone(), self.sigma.clone());
            for (m, s) in [(&mut up, step), (&mut down, -step)] {
                m[(*i, *j)] += s;
                if i != j {
                    m[(*j, *i)] += s;
                }
            }
            slopes.push(central([&self.coefficients, &self.coefficients], [&up, &down], step)?);
        }
        let s = &self.sigma;
        add(&slopes, &|a, b| {
            let ((i, j), (p, q)) = (pairs[a], pairs[b]);
            (s[(i, p)] * s[(j, q)] + s[(i, q)] * s[(j, p)]) / self.n as f64
        });
        Ok(variance.into_iter().map(|v| Mat::from_fn(k, k, |i, j| v[(i, j)].max(0.0).sqrt())).collect())
    }

    /// Share of the forecast variance of `i` after `h` periods due to shocks
    /// in `j`.
    pub fn variance_shares(&self, h: usize) -> Result<Vec<Mat<f64>>> {
        let k = self.k();
        let mut sum = Mat::<f64>::zeros(k, k);
        Ok(self
            .impulse(h.saturating_sub(1))?
            .iter()
            .map(|r| {
                sum += Mat::from_fn(k, k, |i, j| r[(i, j)].powi(2));
                Mat::from_fn(k, k, |i, j| sum[(i, j)] / (0..k).map(|c| sum[(i, c)]).sum::<f64>())
            })
            .collect())
    }

    /// Forecasts of every series and their standard errors.
    pub fn forecast(&self, h: usize) -> (Vec<Vec<f64>>, Vec<Vec<f64>>) {
        let k = self.k();
        let mut path = self.tail.clone();
        for _ in 0..h {
            let next: Vec<f64> = (0..k)
                .map(|e| {
                    let mut v = self.coefficients[(0, e)];
                    for l in 1..=self.lags {
                        for (j, s) in path.iter().enumerate() {
                            v += self.coefficients[(1 + (l - 1) * k + j, e)] * s[s.len() - l];
                        }
                    }
                    v
                })
                .collect();
            path.iter_mut().zip(next).for_each(|(p, v)| p.push(v));
        }
        let mut variance = vec![0.0; k];
        let mut errors = vec![Vec::with_capacity(h); k];
        for psi in self.moving_average(&self.coefficients, h.saturating_sub(1)) {
            let c = &psi * &self.sigma * psi.transpose();
            for i in 0..k {
                variance[i] += c[(i, i)];
                errors[i].push(variance[i].sqrt());
            }
        }
        (path.into_iter().map(|p| p[self.lags..].to_vec()).collect(), errors)
    }

    /// Largest modulus of the roots of the system: below 1 it is stable.
    pub fn largest_root(&self) -> f64 {
        let (k, p) = (self.k(), self.lags);
        let size = k * p;
        let companion = Mat::from_fn(size, size, |i, j| if i < k { self.coefficients[(1 + j, i)] } else { f64::from(u8::from(i - k == j)) });
        companion.eigenvalues().map_or(f64::NAN, |v| v.iter().map(|z| z.re.hypot(z.im)).fold(0.0, f64::max))
    }

    /// F test of the hypothesis that the lags of `cause` do not help to
    /// predict `effect`: statistic, degrees of freedom and p-value.
    pub fn causality(&self, cause: usize, effect: usize) -> Result<(f64, f64, f64, f64)> {
        let (k, p) = (self.k(), self.lags);
        let at = |l: usize| 1 + l * k + cause;
        let b = Mat::from_fn(p, 1, |l, _| self.coefficients[(at(l), effect)]);
        let v = Mat::from_fn(p, p, |a, c| self.inverse[(at(a), at(c))] * self.sigma[(effect, effect)]);
        let w = solve_spd(v.as_ref(), b.as_ref(), t!("el contraste de causalidad"))?;
        let f = (0..p).map(|l| b[(l, 0)] * w[(l, 0)]).sum::<f64>() / p as f64;
        let d2 = k as f64 * self.df_residual();
        Ok((f, p as f64, d2, f_sf(f, p as f64, d2)))
    }

    /// Adjusted portmanteau test of the residuals up to lag `h`.
    pub fn whiteness(&self, h: usize) -> Result<(f64, f64, f64)> {
        let (k, n) = (self.k(), self.n);
        let cov = |l: usize| Mat::from_fn(k, k, |a, b| (l..n).map(|i| self.residuals[a][i] * self.residuals[b][i - l]).sum::<f64>() / n as f64);
        let inv = inverse_spd(cov(0).as_ref(), t!("la covarianza de los residuos"))?;
        let mut q = 0.0;
        for l in 1..=h {
            let c = cov(l);
            let m = c.transpose() * &inv * &c * &inv;
            q += (0..k).map(|i| m[(i, i)]).sum::<f64>() / (n - l) as f64;
        }
        q *= (n * n) as f64;
        let df = (k * k * h.saturating_sub(self.lags)).max(1) as f64;
        Ok((q, df, chi2_sf(q, df)))
    }
}

/// Johansen's test with an unrestricted constant.
#[derive(Debug, Clone)]
pub struct Johansen {
    /// Descending.
    pub eigenvalues: Vec<f64>,
    pub trace: Vec<f64>,
    pub largest: Vec<f64>,
    /// Cointegrating vectors in columns, the first series with weight 1.
    pub vectors: Mat<f64>,
    /// Speed at which every series corrects each deviation, in columns.
    pub adjustment: Mat<f64>,
}

/// Critical values at 10 %, 5 % and 1 % by number of remaining relations
/// (MacKinnon, Haug and Michelis, 1999).
pub const TRACE: [[f64; 3]; 6] = [[2.7055, 3.8415, 6.6349], [13.4294, 15.4943, 19.9349], [27.0669, 29.7961, 35.4628], [44.4929, 47.8545, 54.6815], [65.8202, 69.8189, 77.8202], [91.1090, 95.7542, 104.9637]];
pub const LARGEST: [[f64; 3]; 6] = [[2.7055, 3.8415, 6.6349], [12.2971, 14.2639, 18.5200], [18.8928, 21.1314, 25.8650], [25.1236, 27.5858, 32.7172], [31.2379, 33.8777, 39.3693], [37.2786, 40.0763, 45.8662]];

/// `lags` is the number of lagged differences of the model.
pub fn johansen(y: &[Vec<f64>], lags: usize) -> Result<Johansen> {
    let (k, total) = (y.len(), y[0].len());
    if !(2..=6).contains(&k) {
        return Err(StatError::invalid(t!("El contraste de Johansen admite entre 2 y 6 series.")));
    }
    let context = t!("el contraste de Johansen");
    let m = 1 + k * lags;
    if total < lags + 1 + m + 2 * k + 5 {
        return Err(StatError::insufficient(context, lags + 1 + m + 2 * k + 5, total));
    }
    let n = total - lags - 1;
    // Centred and scaled: the test does not depend on the units.
    let scale: Vec<(f64, f64)> = y.iter().map(|s| (stataxis_stats::descriptive::mean(s), stataxis_stats::descriptive::std_dev(s))).collect();
    let z: Vec<Vec<f64>> = y.iter().zip(&scale).map(|(s, (m, d))| s.iter().map(|v| (v - m) / d).collect()).collect();
    let d = |s: &[f64], i: usize| s[i] - s[i - 1];
    let mut cols = vec![vec![1.0; n]];
    for l in 1..=lags {
        cols.extend(z.iter().map(|s| (0..n).map(|i| d(s, lags + 1 + i - l)).collect::<Vec<f64>>()));
    }
    let x = from_columns(&cols);
    let gram = x.transpose() * &x;
    let clean = |a: Mat<f64>| -> Result<Mat<f64>> {
        let b = solve_spd(gram.as_ref(), (x.transpose() * &a).as_ref(), context)?;
        Ok(&a - &x * b)
    };
    let r0 = clean(Mat::from_fn(n, k, |i, j| d(&z[j], lags + 1 + i)))?;
    let r1 = clean(Mat::from_fn(n, k, |i, j| z[j][lags + i]))?;
    let product = |a: &Mat<f64>, b: &Mat<f64>| {
        let c = a.transpose() * b;
        Mat::from_fn(k, k, |i, j| c[(i, j)] / n as f64)
    };
    let (s00, s01, s11) = (product(&r0, &r0), product(&r0, &r1), product(&r1, &r1));
    let l = cholesky(s11.as_ref(), context)?;
    // Inverse of the triangular factor, by substitution.
    let mut li = Mat::<f64>::zeros(k, k);
    for c in 0..k {
        for r in c..k {
            let known: f64 = (c..r).map(|j| l[(r, j)] * li[(j, c)]).sum();
            li[(r, c)] = (f64::from(u8::from(r == c)) - known) / l[(r, r)];
        }
    }
    let inner = s01.transpose() * solve_spd(s00.as_ref(), s01.as_ref(), context)?;
    let q = &li * inner * li.transpose();
    let q = Mat::from_fn(k, k, |i, j| 0.5 * (q[(i, j)] + q[(j, i)]));
    let (values, u) = eigen_symmetric(q.as_ref())?;
    let mut order: Vec<usize> = (0..k).collect();
    order.sort_by(|a, b| values[*b].total_cmp(&values[*a]));
    let eigenvalues: Vec<f64> = order.iter().map(|i| values[*i].clamp(0.0, 1.0 - 1e-15)).collect();
    let v = li.transpose() * &u;
    // Back to the units of the series, with the first one as reference.
    let beta = Mat::from_fn(k, k, |i, c| v[(i, order[c])]);
    let alpha = &s01 * &beta;
    let lead: Vec<f64> = (0..k).map(|c| beta[(0, c)] / scale[0].1).collect();
    let nf = n as f64;
    let largest: Vec<f64> = eigenvalues.iter().map(|e| -nf * (1.0 - e).ln()).collect();
    Ok(Johansen {
        trace: (0..k).map(|i| largest[i..].iter().sum()).collect(),
        largest,
        eigenvalues,
        vectors: Mat::from_fn(k, k, |i, c| beta[(i, c)] / scale[i].1 / lead[c]),
        adjustment: Mat::from_fn(k, k, |i, c| alpha[(i, c)] * scale[i].1 * lead[c]),
    })
}
