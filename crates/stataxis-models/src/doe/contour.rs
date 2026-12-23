//! Level lines of a surface.

use stataxis_core::format::clean;
use stataxis_core::{ChartData, LevelLine, PointSet};

const STEPS: usize = 48;
/// Height of a triangle of side one.
pub const TALL: f64 = 0.866_025_403_784_438_6;

/// Between six and twelve round values inside a range.
fn levels(lo: f64, hi: f64) -> Vec<f64> {
    let raw = (hi - lo) / 9.0;
    if !(raw > 0.0 && raw.is_finite()) {
        return vec![];
    }
    let unit = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].into_iter().map(|m| m * unit).find(|s| *s >= raw).unwrap_or(raw);
    let mut k = (lo / step).floor() + 1.0;
    let mut out = vec![];
    while k * step < hi {
        out.push(clean(k * step));
        k += 1.0;
    }
    out
}

/// Surface over a rectangle or, with `corners`, over the triangle of three
/// components, where `f` receives the position in the plane.
pub fn contour(xs: (f64, f64), ys: (f64, f64), points: Vec<PointSet>, corners: Vec<String>, f: &dyn Fn(f64, f64) -> f64) -> ChartData {
    let axis = |r: (f64, f64)| (0..=STEPS).map(|i| r.0 + (r.1 - r.0) * i as f64 / STEPS as f64).collect::<Vec<f64>>();
    let (x, y) = (axis(xs), axis(ys));
    let values: Vec<Vec<f64>> = y.iter().map(|b| x.iter().map(|a| f(*a, *b)).collect()).collect();
    let inside = |a: f64, b: f64| corners.len() != 3 || proportions(a, b).iter().all(|p| *p > -1e-9);
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for (b, row) in y.iter().zip(&values) {
        for (a, v) in x.iter().zip(row) {
            if v.is_finite() && inside(*a, *b) {
                (lo, hi) = (lo.min(*v), hi.max(*v));
            }
        }
    }
    let lines = levels(lo, hi)
        .into_iter()
        .map(|level| {
            let mut segments = vec![];
            for i in 0..STEPS {
                for j in 0..STEPS {
                    // Corners in circular order.
                    let c = [(i, j), (i, j + 1), (i + 1, j + 1), (i + 1, j)];
                    let mut cuts = vec![];
                    for k in 0..4 {
                        let ((r0, c0), (r1, c1)) = (c[k], c[(k + 1) % 4]);
                        let (a, b) = (values[r0][c0], values[r1][c1]);
                        if (a > level) != (b > level) {
                            let t = (level - a) / (b - a);
                            cuts.push((x[c0] + t * (x[c1] - x[c0]), y[r0] + t * (y[r1] - y[r0])));
                        }
                    }
                    if cuts.len() == 4 && (values[i][j] > level) != (c.iter().map(|(r, c)| values[*r][*c]).sum::<f64>() / 4.0 > level) {
                        // The saddle joins the other two corners.
                        cuts.rotate_left(1);
                    }
                    for p in cuts.chunks_exact(2) {
                        let middle = ((p[0].0 + p[1].0) / 2.0, (p[0].1 + p[1].1) / 2.0);
                        if inside(middle.0, middle.1) {
                            segments.push([p[0].0, p[0].1, p[1].0, p[1].1]);
                        }
                    }
                }
            }
            LevelLine { value: level, segments }
        })
        .filter(|l| !l.segments.is_empty())
        .collect();
    ChartData::Contour { x, y, values, lines, points, corners }
}

/// Position in the plane of three proportions: the third one is at the top.
pub fn position(p: &[f64]) -> (f64, f64) {
    let total: f64 = p.iter().sum();
    ((p[1] + p[2] / 2.0) / total, p[2] / total * TALL)
}

pub fn proportions(x: f64, y: f64) -> [f64; 3] {
    let c = y / TALL;
    let b = x - c / 2.0;
    [1.0 - b - c, b, c]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_of_a_cone_are_circles() {
        let ChartData::Contour { lines, .. } = contour((-2.0, 2.0), (-2.0, 2.0), vec![], vec![], &|a, b| a * a + b * b) else { panic!() };
        assert!((6..=12).contains(&lines.len()));
        for l in &lines {
            assert!(l.segments.iter().all(|s| ((s[0] * s[0] + s[1] * s[1]) - l.value).abs() < 0.01));
        }
        let p = [0.2, 0.3, 0.5];
        let (x, y) = position(&p);
        assert!(proportions(x, y).iter().zip(p).all(|(a, b)| (a - b).abs() < 1e-12));
    }
}
