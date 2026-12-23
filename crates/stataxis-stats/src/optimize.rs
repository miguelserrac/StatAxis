//! Deterministic derivative-free minimisation (Nelder-Mead) and root finding.

pub struct Minimum {
    pub x: Vec<f64>,
    pub value: f64,
    pub converged: bool,
}

/// Adaptive Nelder-Mead with restarts from the best vertex.
pub fn nelder_mead(
    f: impl Fn(&[f64]) -> f64,
    start: &[f64],
    step: &[f64],
    max_iter: usize,
    tol: f64,
) -> Minimum {
    let mut best = start.to_vec();
    let mut best_value = safe(f(start));
    let mut converged = false;
    for restart in 0..4 {
        let scale = [1.0, 0.25, 0.05, 0.01][restart];
        let steps: Vec<f64> = step.iter().map(|s| s * scale).collect();
        let (x, v, ok) = simplex(&f, &best, &steps, max_iter, tol);
        let gain = best_value - v;
        if v <= best_value {
            best = x;
            best_value = v;
        }
        converged = ok;
        if restart > 0 && ok && gain.abs() <= tol * (1.0 + best_value.abs()) {
            break;
        }
    }
    Minimum {
        x: best,
        value: best_value,
        converged,
    }
}

fn safe(v: f64) -> f64 {
    if v.is_nan() {
        f64::INFINITY
    } else {
        v
    }
}

fn simplex(
    f: &impl Fn(&[f64]) -> f64,
    start: &[f64],
    step: &[f64],
    max_iter: usize,
    tol: f64,
) -> (Vec<f64>, f64, bool) {
    let n = start.len();
    if n == 0 {
        return (Vec::new(), safe(f(&[])), true);
    }
    let nf = n as f64;
    let (alpha, beta, gamma, delta) = (1.0, 1.0 + 2.0 / nf, 0.75 - 0.5 / nf, 1.0 - 1.0 / nf.max(2.0));
    let mut pts: Vec<(Vec<f64>, f64)> = Vec::with_capacity(n + 1);
    pts.push((start.to_vec(), safe(f(start))));
    for i in 0..n {
        let mut p = start.to_vec();
        p[i] += if step[i] == 0.0 { 1e-3 } else { step[i] };
        let v = safe(f(&p));
        pts.push((p, v));
    }
    for _ in 0..max_iter {
        pts.sort_by(|a, b| a.1.total_cmp(&b.1));
        let spread = pts[n].1 - pts[0].1;
        let size = (0..n)
            .map(|j| pts.iter().map(|p| (p.0[j] - pts[0].0[j]).abs()).fold(0.0, f64::max))
            .fold(0.0, f64::max);
        if spread.abs() <= tol * (1.0 + pts[0].1.abs()) && size <= tol.sqrt() {
            return (pts[0].0.clone(), pts[0].1, true);
        }
        let centroid: Vec<f64> = (0..n)
            .map(|j| pts[..n].iter().map(|p| p.0[j]).sum::<f64>() / nf)
            .collect();
        let along = |t: f64| -> Vec<f64> {
            (0..n).map(|j| centroid[j] + t * (pts[n].0[j] - centroid[j])).collect()
        };
        let xr = along(-alpha);
        let fr = safe(f(&xr));
        if fr < pts[0].1 {
            let xe = along(-beta);
            let fe = safe(f(&xe));
            pts[n] = if fe < fr { (xe, fe) } else { (xr, fr) };
        } else if fr < pts[n - 1].1 {
            pts[n] = (xr, fr);
        } else {
            let xc = along(if fr < pts[n].1 { -gamma } else { gamma });
            let fc = safe(f(&xc));
            if fc < fr.min(pts[n].1) {
                pts[n] = (xc, fc);
            } else {
                let base = pts[0].0.clone();
                for p in pts.iter_mut().skip(1) {
                    for (v, b) in p.0.iter_mut().zip(&base) {
                        *v = b + delta.min(0.5) * (*v - b);
                    }
                    p.1 = safe(f(&p.0));
                }
            }
        }
    }
    pts.sort_by(|a, b| a.1.total_cmp(&b.1));
    (pts[0].0.clone(), pts[0].1, false)
}

/// Bisection on a bracketing interval.
pub fn bisect(f: impl Fn(f64) -> f64, mut lo: f64, mut hi: f64, iterations: usize) -> f64 {
    let sign = f(lo) > 0.0;
    for _ in 0..iterations {
        let mid = 0.5 * (lo + hi);
        if (f(mid) > 0.0) == sign {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// Quasi-Newton minimisation of a function that returns its gradient.
pub fn bfgs(f: impl Fn(&[f64]) -> (f64, Vec<f64>), start: &[f64], max_iter: usize, tol: f64) -> Minimum {
    let n = start.len();
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let identity = || (0..n).map(|i| (0..n).map(|j| if i == j { 1.0 } else { 0.0 }).collect()).collect::<Vec<Vec<f64>>>();
    let mut x = start.to_vec();
    let (mut v, mut g) = f(&x);
    let mut h = identity();
    let mut fresh = true;
    // Steps in a row that no longer lower the value beyond its rounding.
    let mut idle = 0;
    for _ in 0..max_iter {
        if g.iter().all(|g| g.abs() <= tol) {
            return Minimum { x, value: v, converged: true };
        }
        let mut d: Vec<f64> = h.iter().map(|r| -dot(r, &g)).collect();
        if dot(&d, &g) >= 0.0 {
            h = identity();
            fresh = true;
            d = g.iter().map(|g| -g).collect();
        }
        let slope = dot(&d, &g);
        let longest = d.iter().fold(0.0f64, |m, d| m.max(d.abs()));
        let mut step = if longest > 2.0 { 2.0 / longest } else { 1.0 };
        let mut found = None;
        for _ in 0..50 {
            let y: Vec<f64> = x.iter().zip(&d).map(|(x, d)| x + step * d).collect();
            let (w, k) = f(&y);
            if w.is_finite() && w <= v + 1e-4 * step * slope + 1e-15 * v.abs() {
                found = Some((y, w, k));
                break;
            }
            step *= 0.5;
        }
        let Some((y, w, k)) = found else {
            if fresh {
                break;
            }
            h = identity();
            fresh = true;
            continue;
        };
        let s: Vec<f64> = y.iter().zip(&x).map(|(a, b)| a - b).collect();
        let u: Vec<f64> = k.iter().zip(&g).map(|(a, b)| a - b).collect();
        let su = dot(&s, &u);
        if su > 1e-14 * (dot(&s, &s) * dot(&u, &u)).sqrt() && su > 0.0 {
            if fresh {
                let scale = su / dot(&u, &u);
                h.iter_mut().flatten().for_each(|v| *v *= scale);
            }
            let hu: Vec<f64> = h.iter().map(|r| dot(r, &u)).collect();
            let c = (1.0 + dot(&u, &hu) / su) / su;
            for i in 0..n {
                for j in 0..n {
                    h[i][j] += c * s[i] * s[j] - (hu[i] * s[j] + s[i] * hu[j]) / su;
                }
            }
            fresh = false;
        }
        idle = if v - w <= 1e-15 * v.abs().max(1e-3) { idle + 1 } else { 0 };
        (x, v, g) = (y, w, k);
        if idle == 5 {
            break;
        }
    }
    let converged = g.iter().all(|g| g.abs() <= tol.sqrt());
    Minimum { x, value: v, converged }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rosenbrock_with_its_gradient() {
        let f = |x: &[f64]| ((1.0 - x[0]).powi(2) + 100.0 * (x[1] - x[0] * x[0]).powi(2), vec![-2.0 * (1.0 - x[0]) - 400.0 * x[0] * (x[1] - x[0] * x[0]), 200.0 * (x[1] - x[0] * x[0])]);
        let r = bfgs(f, &[-1.2, 1.0], 200, 1e-10);
        assert!(r.converged && (r.x[0] - 1.0).abs() < 1e-8 && (r.x[1] - 1.0).abs() < 1e-8);
        assert!(!bfgs(f, &[-1.2, 1.0], 3, 1e-10).converged);
    }

    #[test]
    fn rosenbrock() {
        let r = nelder_mead(
            |x| (1.0 - x[0]).powi(2) + 100.0 * (x[1] - x[0] * x[0]).powi(2),
            &[-1.2, 1.0],
            &[0.5, 0.5],
            5_000,
            1e-14,
        );
        assert!(r.converged);
        assert!((r.x[0] - 1.0).abs() < 1e-5 && (r.x[1] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn root() {
        assert!((bisect(|x| x * x - 2.0, 0.0, 2.0, 80) - 2f64.sqrt()).abs() < 1e-14);
    }
}
