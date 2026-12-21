//! Largest-Triangle-Three-Buckets downsampling.

/// Indices of the points kept when reducing the series to `threshold` points.
/// The first and last points are always preserved.
pub fn lttb_indices(x: &[f64], y: &[f64], threshold: usize) -> Vec<usize> {
    let n = x.len().min(y.len());
    if threshold >= n || threshold < 3 {
        return (0..n).collect();
    }
    let val = |v: f64| if v.is_finite() { v } else { 0.0 };
    let every = (n - 2) as f64 / (threshold - 2) as f64;
    let mut out = Vec::with_capacity(threshold);
    out.push(0);
    let mut a = 0usize;
    for i in 0..threshold - 2 {
        let start = (i as f64 * every) as usize + 1;
        let end = (((i + 1) as f64 * every) as usize + 1).min(n - 1);
        let next_end = (((i + 2) as f64 * every) as usize + 1).min(n);
        let count = (next_end - end).max(1) as f64;
        let (mut ax, mut ay) = (0.0, 0.0);
        for j in end..next_end {
            ax += val(x[j]);
            ay += val(y[j]);
        }
        ax /= count;
        ay /= count;
        let (px, py) = (val(x[a]), val(y[a]));
        let (mut best, mut best_area) = (start, -1.0);
        for j in start..end {
            let area = ((px - ax) * (val(y[j]) - py) - (px - val(x[j])) * (ay - py)).abs();
            if area > best_area {
                best_area = area;
                best = j;
            }
        }
        out.push(best);
        a = best;
    }
    out.push(n - 1);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_endpoints_and_spikes() {
        let n = 20_000;
        let x: Vec<f64> = (0..n).map(|i| i as f64).collect();
        let mut y: Vec<f64> = x.iter().map(|v| (v / 500.0).sin()).collect();
        y[12_345] = 50.0;
        let idx = lttb_indices(&x, &y, 1_000);
        assert_eq!(idx.len(), 1_000);
        assert_eq!((idx[0], idx[999]), (0, n - 1));
        assert!(idx.contains(&12_345));
        assert!(idx.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn short_series_untouched() {
        assert_eq!(lttb_indices(&[1.0, 2.0], &[1.0, 2.0], 10), vec![0, 1]);
    }
}
