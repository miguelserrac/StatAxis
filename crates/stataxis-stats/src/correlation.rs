//! Pearson, Spearman and Kendall correlations.

use stataxis_core::t;
use crate::descriptive::{mean, ranks};
use crate::dist::{norm_two_sided, t_two_sided};
use stataxis_core::{Result, StatError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CorrelationMethod {
    #[default]
    Pearson,
    Spearman,
    Kendall,
}

impl CorrelationMethod {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pearson => "Pearson",
            Self::Spearman => "Spearman",
            Self::Kendall => "Kendall τ-b",
        }
    }
}

pub fn pearson(x: &[f64], y: &[f64]) -> f64 {
    let (mx, my) = (mean(x), mean(y));
    let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
    for (a, b) in x.iter().zip(y) {
        sxy += (a - mx) * (b - my);
        sxx += (a - mx) * (a - mx);
        syy += (b - my) * (b - my);
    }
    if sxx <= 0.0 || syy <= 0.0 {
        return f64::NAN;
    }
    (sxy / (sxx * syy).sqrt()).clamp(-1.0, 1.0)
}

pub fn spearman(x: &[f64], y: &[f64]) -> f64 {
    pearson(&ranks(x).0, &ranks(y).0)
}

/// Merge sort counting the exchanges needed (discordant pairs).
fn count_swaps(v: &mut [f64], buf: &mut Vec<f64>) -> f64 {
    let n = v.len();
    if n < 2 {
        return 0.0;
    }
    let (l, r) = v.split_at_mut(n / 2);
    let mut swaps = count_swaps(l, buf) + count_swaps(r, buf);
    buf.clear();
    let (mut i, mut j) = (0, 0);
    while i < l.len() && j < r.len() {
        if l[i] <= r[j] {
            buf.push(l[i]);
            i += 1;
        } else {
            swaps += (l.len() - i) as f64;
            buf.push(r[j]);
            j += 1;
        }
    }
    buf.extend_from_slice(&l[i..]);
    buf.extend_from_slice(&r[j..]);
    v.copy_from_slice(buf);
    swaps
}

fn tie_sums(sorted: impl Iterator<Item = bool>) -> [f64; 3] {
    // Sums over tie groups of t(t-1)/2, t(t-1)(t-2) and t(t-1)(2t+5).
    let mut out = [0.0; 3];
    let mut t = 1.0;
    let mut flush = |t: f64| {
        out[0] += t * (t - 1.0) / 2.0;
        out[1] += t * (t - 1.0) * (t - 2.0);
        out[2] += t * (t - 1.0) * (2.0 * t + 5.0);
    };
    for same in sorted {
        if same {
            t += 1.0;
        } else {
            flush(t);
            t = 1.0;
        }
    }
    flush(t);
    out
}

/// Kendall tau-b in O(n log n) with its asymptotic p-value.
pub fn kendall(x: &[f64], y: &[f64]) -> (f64, f64) {
    let n = x.len();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|a, b| x[*a].total_cmp(&x[*b]).then(y[*a].total_cmp(&y[*b])));
    let tx = tie_sums(order.windows(2).map(|w| x[w[0]] == x[w[1]]));
    let txy = tie_sums(order.windows(2).map(|w| x[w[0]] == x[w[1]] && y[w[0]] == y[w[1]]));
    let mut ys: Vec<f64> = order.iter().map(|i| y[*i]).collect();
    let swaps = count_swaps(&mut ys, &mut Vec::with_capacity(n));
    let ty = tie_sums(ys.windows(2).map(|w| w[0] == w[1]));
    let nf = n as f64;
    let n0 = nf * (nf - 1.0) / 2.0;
    let s = n0 - tx[0] - ty[0] + txy[0] - 2.0 * swaps;
    let denom = ((n0 - tx[0]) * (n0 - ty[0])).sqrt();
    if denom <= 0.0 {
        return (f64::NAN, f64::NAN);
    }
    let v0 = nf * (nf - 1.0) * (2.0 * nf + 5.0);
    let mut var = (v0 - tx[2] - ty[2]) / 18.0 + 2.0 * tx[0] * ty[0] / (nf * (nf - 1.0));
    if n > 2 {
        var += tx[1] * ty[1] / (9.0 * nf * (nf - 1.0) * (nf - 2.0));
    }
    ((s / denom).clamp(-1.0, 1.0), norm_two_sided(s / var.sqrt()))
}

/// Coefficient and p-value.
pub fn correlate(x: &[f64], y: &[f64], method: CorrelationMethod) -> Result<(f64, f64)> {
    let n = x.len();
    if n < 4 {
        return Err(StatError::insufficient(t!("la correlación"), 4, n));
    }
    let r = match method {
        CorrelationMethod::Pearson => pearson(x, y),
        CorrelationMethod::Spearman => spearman(x, y),
        CorrelationMethod::Kendall => return Ok(kendall(x, y)),
    };
    let df = (n - 2) as f64;
    let p = if r.abs() >= 1.0 {
        0.0
    } else {
        t_two_sided(r * (df / (1.0 - r * r)).sqrt(), df)
    };
    Ok((r, p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perfect_and_known() {
        let x = [1.0, 2.0, 3.0, 4.0, 5.0];
        let y = [2.0, 1.0, 4.0, 3.0, 5.0];
        assert!((pearson(&x, &y) - 0.8).abs() < 1e-12);
        assert!((spearman(&x, &y) - 0.8).abs() < 1e-12);
        // Two discordant pairs out of ten.
        assert!((kendall(&x, &y).0 - 0.6).abs() < 1e-12);
        assert_eq!(correlate(&x, &x, CorrelationMethod::Pearson).unwrap(), (1.0, 0.0));
        assert!(pearson(&x, &[1.0; 5]).is_nan());
    }

    #[test]
    fn kendall_matches_brute_force_with_ties() {
        let x: Vec<f64> = (0..60).map(|i| f64::from((i * 7) % 11)).collect();
        let y: Vec<f64> = (0..60).map(|i| f64::from((i * 5) % 13)).collect();
        let (mut s, mut tx, mut ty) = (0.0, 0.0, 0.0);
        for i in 0..60 {
            for j in 0..i {
                let (a, b) = (x[i] - x[j], y[i] - y[j]);
                s += (a * b).partial_cmp(&0.0).map_or(0.0, |o| f64::from(o as i8));
                tx += f64::from(u8::from(a != 0.0));
                ty += f64::from(u8::from(b != 0.0));
            }
        }
        assert!((kendall(&x, &y).0 - s / f64::sqrt(tx * ty)).abs() < 1e-12);
    }
}
