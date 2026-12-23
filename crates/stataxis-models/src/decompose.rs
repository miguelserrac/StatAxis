//! MSTL decomposition, exponential smoothing and series diagnostics (augurs).

use stataxis_core::{t, tf};
use augurs::changepoint::{Detector as _, NormalGammaDetector};
use augurs::ets::AutoETS;
use augurs::mstl::MSTLModel;
use augurs::outlier::{MADDetector, OutlierDetector as _};
use augurs::seasons::{Detector as _, PeriodogramDetector};
use augurs::{Fit, Predict};
use stataxis_core::{Result, StatError};
use stataxis_stats::descriptive::{mean, std_dev, variance};

#[derive(Debug, Clone, serde::Serialize)]
pub struct Decomposition {
    pub trend: Vec<f64>,
    pub seasonal: Vec<(usize, Vec<f64>)>,
    pub remainder: Vec<f64>,
    pub trend_strength: f64,
    pub seasonal_strength: Vec<f64>,
}

#[derive(Debug, Clone)]
pub struct SmoothingForecast {
    pub label: String,
    pub fitted: Vec<f64>,
    pub mean: Vec<f64>,
    pub low80: Vec<f64>,
    pub high80: Vec<f64>,
    pub low95: Vec<f64>,
    pub high95: Vec<f64>,
    pub aicc: Option<f64>,
    /// Estimated quantities.
    pub count: usize,
}

fn model_err(context: &'static str) -> impl Fn(String) -> StatError {
    move |e| StatError::Internal(format!("{context}: {e}"))
}

/// Keeps the periods that fit at least twice in the series, ascending.
pub fn usable_periods(periods: &[usize], n: usize) -> Vec<usize> {
    let mut p: Vec<usize> = periods.iter().copied().filter(|p| *p > 1 && 2 * p < n).collect();
    p.sort_unstable();
    p.dedup();
    p
}

pub fn mstl(y: &[f64], periods: &[usize]) -> Result<Decomposition> {
    let periods = usable_periods(periods, y.len());
    if periods.is_empty() {
        return Err(StatError::invalid(
            t!("La descomposición necesita un periodo estacional que quepa al menos dos veces en la serie."),
        ));
    }
    // Centring preserves precision in the single-precision STL core.
    let m = mean(y);
    let centred: Vec<f64> = y.iter().map(|v| v - m).collect();
    let fit = MSTLModel::naive(periods.clone())
        .fit(&centred)
        .map_err(|e| model_err("MSTL")(e.to_string()))?;
    let f = fit.fit();
    let seasonal: Vec<(usize, Vec<f64>)> = periods
        .iter()
        .zip(f.seasonal())
        .map(|(p, s)| (*p, s.iter().map(|v| f64::from(*v)).collect()))
        .collect();
    let trend: Vec<f64> = f.trend().iter().map(|v| f64::from(*v) + m).collect();
    let remainder: Vec<f64> = (0..y.len())
        .map(|i| y[i] - trend[i] - seasonal.iter().map(|s| s.1[i]).sum::<f64>())
        .collect();
    let strength = |c: &[f64]| {
        let sum: Vec<f64> = c.iter().zip(&remainder).map(|(a, b)| a + b).collect();
        (1.0 - variance(&remainder) / variance(&sum)).max(0.0)
    };
    Ok(Decomposition {
        trend_strength: strength(&trend),
        seasonal_strength: seasonal.iter().map(|s| strength(&s.1)).collect(),
        trend,
        seasonal,
        remainder,
    })
}

/// ETS on the series, or on its seasonally adjusted version when periods are given.
pub fn smoothing_forecast(y: &[f64], periods: &[usize], horizon: usize) -> Result<SmoothingForecast> {
    if y.len() < 10 {
        return Err(StatError::insufficient("ETS", 10, y.len()));
    }
    let periods = usable_periods(periods, y.len());
    let (level, scale) = (mean(y), std_dev(y));
    if scale <= 0.0 || scale.is_nan() {
        return Err(StatError::invalid(t!("La serie es constante: la previsión es su propio valor.")));
    }
    // Additive errors allow any affine rescaling.
    let z: Vec<f64> = y.iter().map(|v| (v - level) / scale).collect();
    let ets = || AutoETS::new(1, "AZN").map_err(|e| model_err("ETS")(e.to_string()));
    let collect = |f80: augurs::Forecast, f95: augurs::Forecast, fitted: augurs::Forecast, label: String, aicc: Option<f64>, count: usize| {
        let back = |v: &[f64]| v.iter().map(|x| level + scale * x).collect::<Vec<_>>();
        let (Some(i80), Some(i95)) = (&f80.intervals, &f95.intervals) else {
            return Err(StatError::Internal(t!("ETS no devolvió intervalos").into()));
        };
        Ok(SmoothingForecast {
            label,
            fitted: back(&fitted.point),
            mean: back(&f80.point),
            low80: back(&i80.lower),
            high80: back(&i80.upper),
            low95: back(&i95.lower),
            high95: back(&i95.upper),
            aicc,
            count,
        })
    };
    if periods.is_empty() {
        let fit = ets()?.fit(&z).map_err(|e| model_err("ETS")(e.to_string()))?;
        let p = |l| fit.predict(horizon, l).map_err(|e| model_err("ETS")(e.to_string()));
        let inside = fit.predict_in_sample(None).map_err(|e| model_err("ETS")(e.to_string()))?;
        let damped = if fit.model().damped() { t!(" con tendencia amortiguada") } else { "" };
        let sloped = fit.model().model_type().trend.included();
        let trend = if sloped { "A" } else { "N" };
        let count = 2 + 2 * usize::from(sloped) + usize::from(fit.model().damped());
        collect(p(0.80)?, p(0.95)?, inside, format!("ETS(A,{trend},N){damped}"), Some(fit.model().aicc()), count)
    } else {
        let label = tf!("MSTL + ETS (periodos {})", periods.iter().map(usize::to_string).collect::<Vec<_>>().join(", "));
        // A level and a slope with their weights, and one value per season.
        let count = 4 + periods.iter().map(|p| p - 1).sum::<usize>();
        let fit = MSTLModel::new(periods, ets()?.into_trend_model())
            .fit(&z)
            .map_err(|e| model_err("MSTL + ETS")(e.to_string()))?;
        let p = |l| fit.predict(horizon, l).map_err(|e| model_err("MSTL + ETS")(e.to_string()));
        let inside = fit.predict_in_sample(None).map_err(|e| model_err("MSTL + ETS")(e.to_string()))?;
        collect(p(0.80)?, p(0.95)?, inside, label, None, count)
    }
}

/// Seasonal periods suggested by the periodogram and confirmed by a
/// significant autocorrelation peak of the detrended series.
pub fn detect_periods(y: &[f64]) -> Vec<usize> {
    let n = y.len();
    if n < 16 {
        return vec![];
    }
    // Removes the linear trend, which would dominate the low frequencies.
    let (mx, my) = ((n - 1) as f64 / 2.0, mean(y));
    let sxx: f64 = (0..n).map(|i| (i as f64 - mx).powi(2)).sum();
    let slope = (0..n).map(|i| (i as f64 - mx) * (y[i] - my)).sum::<f64>() / sxx;
    let z: Vec<f64> = (0..n).map(|i| y[i] - my - slope * (i as f64 - mx)).collect();
    if variance(&z) <= 1e-20 * (1.0 + my * my) {
        return vec![];
    }
    let mut candidates: Vec<usize> = PeriodogramDetector::builder()
        .min_period(2)
        .build()
        .detect(&z)
        .into_iter()
        .map(|p| p as usize)
        .collect();
    candidates.extend([7, 12, 24, 52, 365].iter().filter(|p| 3 * **p <= n));
    candidates.sort_unstable();
    candidates.dedup();
    let max = candidates.iter().copied().max().unwrap_or(2);
    let r = crate::tsa::acf(&z, (max + 2).min(n - 1));
    let bound = 1.96 / (n as f64).sqrt();
    let mut found: Vec<(usize, f64)> = Vec::new();
    for c in candidates {
        // The peak may be one lag away from the periodogram estimate.
        let peak = (c.saturating_sub(1).max(2)..=c + 1)
            .filter(|k| k + 1 < r.len())
            .filter(|k| r[*k] > r[k - 1] && r[*k] >= r[k + 1] && r[*k] > (2.0 * bound).max(0.1))
            .max_by(|a, b| r[*a].total_cmp(&r[*b]));
        if let Some(k) = peak {
            // Multiples of a shorter period add nothing unless clearly stronger.
            let redundant = found.iter().any(|(p, v)| *p == k || (k % p == 0 && r[k] < v * 1.15));
            if !redundant {
                found.push((k, r[k]));
            }
        }
    }
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    found.truncate(3);
    found.into_iter().map(|p| p.0).collect()
}

/// Positions whose value is anomalous with respect to the rest (double MAD).
pub fn outliers(v: &[f64]) -> Vec<usize> {
    let detector = MADDetector::with_threshold(4.5);
    let Ok(output) = detector.preprocess(&[v]).and_then(|p| detector.detect(&p)) else {
        return vec![];
    };
    output
        .series_results
        .first()
        .map(|s| {
            s.outlier_intervals
                .intervals
                .iter()
                .flat_map(|i| i.start..i.end.unwrap_or(v.len()).max(i.start + 1))
                .filter(|i| *i < v.len())
                .collect()
        })
        .unwrap_or_default()
}

/// Level shifts found by Bayesian online detection on the adjusted series.
pub fn changepoints(v: &[f64]) -> Vec<usize> {
    // Block means bound the quadratic cost on long series.
    let block = v.len().div_ceil(800).max(1);
    let b: Vec<f64> = v.chunks(block).map(mean).collect();
    let s = std_dev(&b);
    if b.len() < 20 || s <= 0.0 || s.is_nan() {
        return vec![];
    }
    let m = mean(&b);
    let z: Vec<f64> = b.iter().map(|x| (x - m) / s).collect();
    let mut points: Vec<usize> = NormalGammaDetector::default().detect_changepoints(&z);
    points.sort_unstable();
    points.dedup();
    let min_gap = (b.len() / 20).max(5);
    let mut out: Vec<usize> = Vec::new();
    for p in points {
        let last = out.last().copied().unwrap_or(0);
        if p < min_gap || p + min_gap > z.len() || p - last < min_gap {
            continue;
        }
        // Keeps only shifts that are large against the local noise.
        let (a, c) = (&z[last..p], &z[p..(p + 4 * min_gap).min(z.len())]);
        let pooled = ((variance(a) + variance(c)) / 2.0).sqrt();
        if (mean(a) - mean(c)).abs() > pooled {
            out.push(p);
        }
    }
    out.into_iter().map(|p| p * block).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use stataxis_core::rng::{open_uniform, seeded_rng};
    use std::f64::consts::TAU;

    fn series(n: usize) -> Vec<f64> {
        let mut r = seeded_rng(4, 0);
        (0..n)
            .map(|t| 100.0 + 0.1 * t as f64 + 8.0 * (t as f64 / 12.0 * TAU).sin() + open_uniform(&mut r) - 0.5)
            .collect()
    }

    #[test]
    fn decomposition_adds_up_and_finds_the_season() {
        let y = series(240);
        assert_eq!(detect_periods(&y).first(), Some(&12));
        let d = mstl(&y, &[12]).unwrap();
        for i in 0..240 {
            assert!((d.trend[i] + d.seasonal[0].1[i] + d.remainder[i] - y[i]).abs() < 1e-9);
        }
        assert!(d.seasonal_strength[0] > 0.95 && d.trend_strength > 0.95);
        assert!(mstl(&y, &[200]).is_err());
    }

    #[test]
    fn seasonal_forecast_tracks_the_pattern() {
        let y = series(264);
        let f = smoothing_forecast(&y[..240], &[12], 24).unwrap();
        let mae = f.mean.iter().zip(&y[240..]).map(|(a, b)| (a - b).abs()).sum::<f64>() / 24.0;
        assert!(mae < 1.5, "{mae}");
        assert!((0..24).all(|i| f.low95[i] < f.low80[i] && f.low80[i] < f.mean[i] && f.high80[i] < f.high95[i]));
        let plain = smoothing_forecast(&y[..240], &[], 5).unwrap();
        assert_eq!((plain.mean.len(), plain.fitted.len()), (5, 240));
    }

    #[test]
    fn anomalies() {
        let mut r = seeded_rng(8, 0);
        let mut v: Vec<f64> = (0..300).map(|_| open_uniform(&mut r)).collect();
        v[120] = 9.0;
        assert_eq!(outliers(&v), [120]);
        let shifted: Vec<f64> = v.iter().enumerate().map(|(i, x)| if i == 120 { 0.5 } else { *x } + if i >= 150 { 3.0 } else { 0.0 }).collect();
        let c = changepoints(&shifted);
        assert!(c.len() == 1 && (c[0] as i64 - 150).abs() <= 5, "{c:?}");
        assert!(detect_periods(&v[130..]).len() <= 1);
    }
}
