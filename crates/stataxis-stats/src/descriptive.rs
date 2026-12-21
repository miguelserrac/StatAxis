//! Moments, quantiles, histograms and outlier rules.

use stataxis_core::BoxGroup;

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Summary {
    pub n: usize,
    pub mean: f64,
    pub std: f64,
    pub variance: f64,
    pub se: f64,
    pub ci_low: f64,
    pub ci_high: f64,
    pub min: f64,
    pub q1: f64,
    pub median: f64,
    pub q3: f64,
    pub max: f64,
    pub iqr: f64,
    pub skewness: f64,
    pub kurtosis: f64,
    pub cv: f64,
    pub sum: f64,
}

pub fn sorted(values: &[f64]) -> Vec<f64> {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    v
}

pub fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len() as f64
}

/// Unbiased sample variance.
pub fn variance(v: &[f64]) -> f64 {
    if v.len() < 2 {
        return f64::NAN;
    }
    let m = mean(v);
    v.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / (v.len() - 1) as f64
}

pub fn std_dev(v: &[f64]) -> f64 {
    variance(v).sqrt()
}

/// Linear-interpolation quantile (type 7) of sorted data.
pub fn quantile_sorted(v: &[f64], p: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    let h = (v.len() - 1) as f64 * p.clamp(0.0, 1.0);
    let i = h.floor() as usize;
    let j = (i + 1).min(v.len() - 1);
    v[i] + (h - i as f64) * (v[j] - v[i])
}

pub fn median(v: &[f64]) -> f64 {
    quantile_sorted(&sorted(v), 0.5)
}

/// Bias-adjusted skewness and excess kurtosis (G1 and G2).
pub fn shape(v: &[f64]) -> (f64, f64) {
    let n = v.len() as f64;
    let m = mean(v);
    let (mut m2, mut m3, mut m4) = (0.0, 0.0, 0.0);
    for x in v {
        let d = x - m;
        let d2 = d * d;
        m2 += d2;
        m3 += d2 * d;
        m4 += d2 * d2;
    }
    m2 /= n;
    m3 /= n;
    m4 /= n;
    if m2 <= 0.0 {
        return (f64::NAN, f64::NAN);
    }
    let g1 = m3 / m2.powf(1.5);
    let g2 = m4 / (m2 * m2) - 3.0;
    let skew = if n > 2.0 {
        g1 * (n * (n - 1.0)).sqrt() / (n - 2.0)
    } else {
        f64::NAN
    };
    let kurt = if n > 3.0 {
        (n - 1.0) / ((n - 2.0) * (n - 3.0)) * ((n + 1.0) * g2 + 6.0)
    } else {
        f64::NAN
    };
    (skew, kurt)
}

pub fn summarize(values: &[f64]) -> Summary {
    let s = sorted(values);
    let n = s.len();
    let m = mean(&s);
    let var = variance(&s);
    let std = var.sqrt();
    let se = std / (n as f64).sqrt();
    let t = if n > 1 {
        crate::dist::t_quantile(0.975, (n - 1) as f64)
    } else {
        f64::NAN
    };
    let (skewness, kurtosis) = shape(&s);
    let (q1, q3) = (quantile_sorted(&s, 0.25), quantile_sorted(&s, 0.75));
    Summary {
        n,
        mean: m,
        std,
        variance: var,
        se,
        ci_low: m - t * se,
        ci_high: m + t * se,
        min: s.first().copied().unwrap_or(f64::NAN),
        q1,
        median: quantile_sorted(&s, 0.5),
        q3,
        max: s.last().copied().unwrap_or(f64::NAN),
        iqr: q3 - q1,
        skewness,
        kurtosis,
        cv: if m == 0.0 { f64::NAN } else { std / m.abs() },
        sum: s.iter().sum(),
    }
}

/// Histogram with Freedman-Diaconis bins (Sturges when the IQR is zero).
pub fn histogram(values: &[f64], bins: Option<usize>) -> (Vec<f64>, Vec<f64>) {
    let s = sorted(values);
    let (Some(&min), Some(&max)) = (s.first(), s.last()) else {
        return (Vec::new(), Vec::new());
    };
    if min == max {
        return (vec![min - 0.5, min + 0.5], vec![s.len() as f64]);
    }
    let n = s.len() as f64;
    let k = bins.unwrap_or_else(|| {
        let iqr = quantile_sorted(&s, 0.75) - quantile_sorted(&s, 0.25);
        let width = 2.0 * iqr / n.cbrt();
        let k = if width > 0.0 {
            ((max - min) / width).ceil()
        } else {
            n.log2().ceil() + 1.0
        };
        k.clamp(5.0, 80.0) as usize
    });
    let width = (max - min) / k as f64;
    let edges: Vec<f64> = (0..=k)
        .map(|i| if i == k { max } else { min + i as f64 * width })
        .collect();
    let mut counts = vec![0.0; k];
    for v in &s {
        counts[(((v - min) / width) as usize).min(k - 1)] += 1.0;
    }
    (edges, counts)
}

/// Tukey box plot. The number of outliers returned is capped at 200.
pub fn box_group(name: &str, values: &[f64]) -> BoxGroup {
    let s = sorted(values);
    let (q1, med, q3) = (
        quantile_sorted(&s, 0.25),
        quantile_sorted(&s, 0.5),
        quantile_sorted(&s, 0.75),
    );
    let (lo, hi) = (q1 - 1.5 * (q3 - q1), q3 + 1.5 * (q3 - q1));
    let inside: Vec<f64> = s.iter().copied().filter(|v| *v >= lo && *v <= hi).collect();
    let out: Vec<f64> = s.iter().copied().filter(|v| *v < lo || *v > hi).collect();
    let step = out.len().div_ceil(200).max(1);
    BoxGroup {
        name: name.into(),
        // With gaps in the data the last value inside the fence can fall short
        // of the interpolated quartile.
        low: inside.first().map_or(q1, |v| v.min(q1)),
        q1,
        median: med,
        q3,
        high: inside.last().map_or(q3, |v| v.max(q3)),
        mean: mean(&s),
        outliers: out.into_iter().step_by(step).collect(),
    }
}

pub fn iqr_outliers(values: &[f64]) -> usize {
    let s = sorted(values);
    let (q1, q3) = (quantile_sorted(&s, 0.25), quantile_sorted(&s, 0.75));
    let w = 1.5 * (q3 - q1);
    s.iter().filter(|v| **v < q1 - w || **v > q3 + w).count()
}

/// Average ranks (1-based) and the tie term `sum(t^3 - t)`.
pub fn ranks(values: &[f64]) -> (Vec<f64>, f64) {
    let n = values.len();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|a, b| values[*a].total_cmp(&values[*b]));
    let mut out = vec![0.0; n];
    let mut ties = 0.0;
    let mut i = 0;
    while i < n {
        let mut j = i;
        while j + 1 < n && values[order[j + 1]] == values[order[i]] {
            j += 1;
        }
        let rank = (i + j) as f64 / 2.0 + 1.0;
        for k in &order[i..=j] {
            out[*k] = rank;
        }
        let t = (j - i + 1) as f64;
        ties += t * t * t - t;
        i = j + 1;
    }
    (out, ties)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_summary() {
        let s = summarize(&[2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]);
        assert_eq!(s.mean, 5.0);
        assert!((s.variance - 32.0 / 7.0).abs() < 1e-12);
        assert_eq!((s.median, s.q1, s.q3), (4.5, 4.0, 5.5));
        assert!((s.skewness - 0.8184875533567997).abs() < 1e-12);
        assert!((s.kurtosis - 0.940625).abs() < 1e-12);
    }

    #[test]
    fn histogram_counts_everything() {
        let v: Vec<f64> = (0..1000).map(|i| (f64::from(i) * 0.7).sin()).collect();
        let (e, c) = histogram(&v, None);
        assert_eq!(e.len(), c.len() + 1);
        assert_eq!(c.iter().sum::<f64>(), 1000.0);
        assert_eq!(histogram(&[3.0, 3.0], None).1, [2.0]);
    }

    #[test]
    fn tied_ranks() {
        let (r, t) = ranks(&[3.0, 1.0, 3.0, 2.0]);
        assert_eq!(r, [3.5, 1.0, 3.5, 2.0]);
        assert_eq!(t, 6.0);
    }

    #[test]
    fn outliers_are_flagged() {
        let mut v: Vec<f64> = (0..20).map(f64::from).collect();
        v.push(100.0);
        assert_eq!(iqr_outliers(&v), 1);
        assert_eq!(box_group("g", &v).outliers, [100.0]);
    }
}
