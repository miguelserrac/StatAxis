//! Design of experiments: tables of runs and the analyses that go with them.

pub mod contour;
pub mod designs;
pub mod desirability;
pub mod mixture;
pub mod screening;
pub mod surface;
pub mod taguchi;

use stataxis_core::rng::{open_uniform, seeded_rng};
use stataxis_stats::dist::norm_quantile;

/// Largest value of `f` from the best of several starts, moving one step at a
/// time along `moves` and combinations of them and halving the step; `fix`
/// brings a point back to the region.
pub(crate) fn climb(starts: &[Vec<f64>], moves: &[Vec<f64>], step: f64, fix: &dyn Fn(&mut Vec<f64>), f: &dyn Fn(&[f64]) -> f64) -> (Vec<f64>, f64) {
    let mut rng = seeded_rng(1, 3_100);
    let mut begin: Vec<(Vec<f64>, f64)> = starts.iter().map(|s| { let mut x = s.clone(); fix(&mut x); let y = f(&x); (x, y) }).collect();
    begin.sort_by(|a, b| b.1.total_cmp(&a.1));
    begin.truncate(12);
    let mut best = (vec![], f64::NEG_INFINITY);
    for (mut x, mut y) in begin {
        let mut h = step;
        while h > step * 1e-8 {
            // Ridges and edges are followed along directions of any slope.
            let mut tries = moves.to_vec();
            for _ in 0..12 * x.len() {
                let mut d = vec![0.0; x.len()];
                for m in moves {
                    let w = norm_quantile(open_uniform(&mut rng));
                    d.iter_mut().zip(m).for_each(|(d, m)| *d += w * m);
                }
                let size = d.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-300);
                tries.push(d.into_iter().map(|v| v / size).collect());
            }
            let mut better = false;
            for m in &tries {
                for sign in [1.0, -1.0] {
                    let mut stride = h;
                    // A good direction is followed while it keeps improving.
                    loop {
                        let mut z: Vec<f64> = x.iter().zip(m).map(|(x, m)| x + sign * stride * m).collect();
                        fix(&mut z);
                        let v = f(&z);
                        if !(v > y + 1e-13 * y.abs().max(1e-300)) {
                            break;
                        }
                        (x, y, better) = (z, v, true);
                        stride *= 1.6;
                    }
                }
            }
            if !better {
                h /= 2.0;
            }
        }
        if y > best.1 || best.0.is_empty() {
            best = (x, y);
        }
    }
    best
}

/// Unit vectors and their pairwise combinations.
pub(crate) fn directions(k: usize) -> Vec<Vec<f64>> {
    let unit = |i: usize| (0..k).map(|j| if i == j { 1.0 } else { 0.0 }).collect::<Vec<f64>>();
    let mut out: Vec<Vec<f64>> = (0..k).map(unit).collect();
    for i in 0..k {
        for j in i + 1..k {
            for s in [1.0, -1.0] {
                let mut v = unit(i);
                v[j] = s;
                out.push(v);
            }
        }
    }
    out
}

/// Corners, centre and middle points of a box from -1 to 1.
pub(crate) fn starts(k: usize) -> Vec<Vec<f64>> {
    let n = 3usize.pow(k.min(5) as u32);
    (0..n).map(|i| (0..k).map(|j| (i / 3usize.pow((j % 5) as u32) % 3) as f64 - 1.0).collect()).collect()
}
