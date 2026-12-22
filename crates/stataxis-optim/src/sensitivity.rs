//! Post-optimal analysis of a linear program from its optimal basis.

use stataxis_core::t;
use crate::problem::{Problem, Relation, Sense};
use faer::Mat;
use stataxis_stats::linalg::solve;

/// Ranges beyond this size are not computed (dense algebra).
pub const MAX_ROWS: usize = 400;
const MAX_COLUMNS: usize = 5_000;

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Sensitivity {
    /// Change in the objective per unit of right-hand side.
    pub shadow_prices: Vec<f64>,
    /// Change in the objective per unit of a variable forced off its bound.
    pub reduced_costs: Vec<f64>,
    /// Allowable `(decrease, increase)` of every right-hand side.
    pub rhs_ranges: Vec<(f64, f64)>,
    /// Allowable `(decrease, increase)` of every objective coefficient.
    pub cost_ranges: Vec<(f64, f64)>,
}

/// `x` and `duals` must come from an optimal vertex. Returns `None` when the
/// problem is too large or no basis can be recovered from them.
pub fn analyse(p: &Problem, x: &[f64], duals: &[f64]) -> Option<Sensitivity> {
    let (n, m) = (p.variables.len(), p.rows.len());
    if m == 0 || m > MAX_ROWS || n > MAX_COLUMNS || p.is_integer() {
        return None;
    }
    let sign = if p.sense == Sense::Maximize { -1.0 } else { 1.0 };
    // Standard form: minimise c'x with A x + s = b and bounds on s.
    let mut a: Vec<Vec<f64>> = vec![vec![0.0; m]; n];
    for (i, r) in p.rows.iter().enumerate() {
        for (j, v) in &r.terms {
            a[*j][i] += v;
        }
    }
    let column = |j: usize| -> Vec<f64> {
        if j < n {
            a[j].clone()
        } else {
            let mut e = vec![0.0; m];
            e[j - n] = 1.0;
            e
        }
    };
    let cost = |j: usize| if j < n { sign * p.variables[j].cost } else { 0.0 };
    let bounds = |j: usize| {
        if j < n {
            (p.variables[j].lower, p.variables[j].upper)
        } else {
            match p.rows[j - n].relation {
                Relation::Le => (0.0, f64::INFINITY),
                Relation::Ge => (f64::NEG_INFINITY, 0.0),
                Relation::Eq => (0.0, 0.0),
            }
        }
    };
    let value: Vec<f64> = (0..n + m).map(|j| if j < n { x[j] } else { p.rows[j - n].rhs - p.rows[j - n].activity(x) }).collect();
    let scale = |j: usize| 1.0 + if j < n { value[j].abs() } else { p.rows[j - n].rhs.abs() };
    let near = |j: usize, b: f64| b.is_finite() && (value[j] - b).abs() <= 1e-7 * scale(j);
    let reduced = |j: usize| if j < n { cost(j) - (0..m).map(|i| sign * duals[i] * a[j][i]).sum::<f64>() } else { -sign * duals[j - n] };

    // Interior columns are basic; the rest of the basis is completed with the
    // columns whose reduced cost is closest to zero.
    let mut order: Vec<(bool, f64, usize)> = (0..n + m)
        .map(|j| {
            let (l, u) = bounds(j);
            let bound = near(j, l) || near(j, u);
            (bound, if bound { reduced(j).abs() } else { 0.0 }, j)
        })
        .collect();
    order.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut basis = Vec::with_capacity(m);
    let mut pivots: Vec<(usize, Vec<f64>)> = Vec::with_capacity(m);
    for (at_bound, _, j) in order {
        if basis.len() == m {
            if !at_bound {
                return None;
            }
            break;
        }
        let mut v = column(j);
        let size = v.iter().fold(0.0f64, |m, x| m.max(x.abs()));
        for (row, q) in &pivots {
            let k = v[*row];
            if k != 0.0 {
                v.iter_mut().zip(q).for_each(|(v, q)| *v -= k * q);
            }
        }
        let (row, best) = v.iter().enumerate().fold((0, 0.0f64), |acc, (i, x)| if x.abs() > acc.1.abs() { (i, *x) } else { acc });
        if best.abs() <= 1e-9 * size.max(1e-12) {
            if !at_bound {
                return None;
            }
            continue;
        }
        v.iter_mut().for_each(|x| *x /= best);
        pivots.push((row, v));
        basis.push(j);
    }
    if basis.len() < m {
        return None;
    }
    let cols: Vec<Vec<f64>> = basis.iter().map(|j| column(*j)).collect();
    let b = Mat::from_fn(m, m, |i, k| cols[k][i]);
    let inverse = solve(b.as_ref(), Mat::<f64>::identity(m, m).as_ref(), t!("la base óptima")).ok()?;
    let y: Vec<f64> = (0..m).map(|i| (0..m).map(|k| cost(basis[k]) * inverse[(k, i)]).sum()).collect();
    let mut position = vec![None; n + m];
    basis.iter().enumerate().for_each(|(k, j)| position[*j] = Some(k));
    let d: Vec<f64> = (0..n + m)
        .map(|j| if position[j].is_some() { 0.0 } else { cost(j) - column(j).iter().zip(&y).map(|(a, y)| a * y).sum::<f64>() })
        .collect();
    let tol = 1e-6 * (1.0 + (0..n).map(|j| cost(j).abs()).fold(0.0, f64::max));
    // Direction in which each non-basic variable may move: +1, -1 or 0 (fixed).
    let moves: Vec<f64> = (0..n + m)
        .map(|j| {
            let (l, u) = bounds(j);
            if l == u { 0.0 } else if near(j, l) { 1.0 } else { -1.0 }
        })
        .collect();
    if (0..n + m).any(|j| position[j].is_none() && d[j] * moves[j] < -tol) {
        return None;
    }

    let clean = |v: f64| if v.abs() <= 1e-9 { 0.0 } else { v };
    let rhs_ranges = (0..m)
        .map(|i| {
            let (mut dec, mut inc) = (f64::INFINITY, f64::INFINITY);
            for (k, j) in basis.iter().enumerate() {
                let g = inverse[(k, i)];
                if g.abs() < 1e-11 {
                    continue;
                }
                let (l, u) = bounds(*j);
                let (up, down) = ((u - value[*j]).max(0.0) / g.abs(), (value[*j] - l).max(0.0) / g.abs());
                let (grow, shrink) = if g > 0.0 { (up, down) } else { (down, up) };
                inc = inc.min(grow);
                dec = dec.min(shrink);
            }
            (clean(dec), clean(inc))
        })
        .collect();
    let cost_ranges = (0..n)
        .map(|j| {
            let (dec, inc) = match position[j] {
                None if moves[j] == 0.0 => (f64::INFINITY, f64::INFINITY),
                None if moves[j] > 0.0 => (d[j].max(0.0), f64::INFINITY),
                None => (f64::INFINITY, (-d[j]).max(0.0)),
                Some(r) => {
                    let (mut dec, mut inc) = (f64::INFINITY, f64::INFINITY);
                    for k in (0..n + m).filter(|k| position[*k].is_none() && moves[*k] != 0.0) {
                        let alpha: f64 = if k < n { (0..m).map(|i| inverse[(r, i)] * a[k][i]).sum() } else { inverse[(r, k - n)] };
                        if alpha.abs() < 1e-11 {
                            continue;
                        }
                        // d_k - Δ·alpha must keep the sign allowed by its bound.
                        let limit = (d[k] * moves[k]).max(0.0) / alpha.abs();
                        if alpha * moves[k] > 0.0 {
                            inc = inc.min(limit);
                        } else {
                            dec = dec.min(limit);
                        }
                    }
                    (dec, inc)
                }
            };
            // Costs were negated when maximising, which swaps both sides.
            if sign < 0.0 { (clean(inc), clean(dec)) } else { (clean(dec), clean(inc)) }
        })
        .collect();
    Some(Sensitivity {
        shadow_prices: y.iter().map(|v| clean(sign * v)).collect(),
        reduced_costs: (0..n).map(|j| clean(sign * d[j])).collect(),
        rhs_ranges,
        cost_ranges,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{Limits, MicroLp, SolverBackend};
    use crate::problem::{Row, Variable};
    use stataxis_core::RunContext;
    use std::time::Duration;

    fn problem(sense: Sense, c: &[f64], rows: &[(&[f64], Relation, f64)]) -> Problem {
        Problem {
            sense,
            variables: c.iter().enumerate().map(|(j, c)| Variable { name: format!("x{j}"), integer: false, lower: 0.0, upper: f64::INFINITY, cost: *c }).collect(),
            rows: rows
                .iter()
                .enumerate()
                .map(|(i, (a, relation, rhs))| Row { name: format!("r{i}"), terms: a.iter().copied().enumerate().filter(|t| t.1 != 0.0).collect(), relation: *relation, rhs: *rhs })
                .collect(),
            offset: 0.0,
        }
    }

    fn solve(p: &Problem) -> (Vec<f64>, Sensitivity) {
        let s = MicroLp.solve(p, Limits { time: Duration::from_secs(5), mip_gap: 0.0 }, &RunContext::default()).unwrap();
        let r = analyse(p, &s.x, s.duals.as_ref().unwrap()).unwrap();
        (s.x, r)
    }

    fn close(a: &[f64], b: &[f64]) {
        assert!(a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a == b || (a - b).abs() < 1e-7), "{a:?} != {b:?}");
    }

    #[test]
    fn wyndor_glass() {
        // Hillier & Lieberman: published solution and allowable ranges.
        let p = problem(Sense::Maximize, &[3.0, 5.0], &[(&[1.0, 0.0], Relation::Le, 4.0), (&[0.0, 2.0], Relation::Le, 12.0), (&[3.0, 2.0], Relation::Le, 18.0)]);
        let (x, s) = solve(&p);
        close(&x, &[2.0, 6.0]);
        close(&s.shadow_prices, &[0.0, 1.5, 1.0]);
        let inf = f64::INFINITY;
        for (got, want) in s.rhs_ranges.iter().zip([(2.0, inf), (6.0, 6.0), (6.0, 6.0)]) {
            close(&[got.0, got.1], &[want.0, want.1]);
        }
        for (got, want) in s.cost_ranges.iter().zip([(3.0, 4.5), (3.0, inf)]) {
            close(&[got.0, got.1], &[want.0, want.1]);
        }
    }

    #[test]
    fn minimisation_with_a_non_basic_variable() {
        // min 2a + 3b + 4c, a + b + c >= 10, a <= 6 (row).
        let p = problem(Sense::Minimize, &[2.0, 3.0, 4.0], &[(&[1.0, 1.0, 1.0], Relation::Ge, 10.0), (&[1.0, 0.0, 0.0], Relation::Le, 6.0)]);
        let (x, s) = solve(&p);
        close(&x, &[6.0, 4.0, 0.0]);
        close(&s.shadow_prices, &[3.0, -1.0]);
        close(&s.reduced_costs, &[0.0, 0.0, 1.0]);
        close(&[s.cost_ranges[2].0, s.cost_ranges[2].1], &[1.0, f64::INFINITY]);
        close(&[s.cost_ranges[1].0, s.cost_ranges[1].1], &[1.0, 1.0]);
        close(&[s.rhs_ranges[0].0, s.rhs_ranges[0].1], &[4.0, f64::INFINITY]);
    }

    #[test]
    fn ranges_agree_with_resolving() {
        // Perturbs every right-hand side inside its range on a dense problem.
        let mut seed = 17u64;
        let mut next = || { seed = (seed * 1_103_515_245 + 12_345) % 2_147_483_648; seed as f64 / 2_147_483_648.0 };
        let rows: Vec<Vec<f64>> = (0..6).map(|_| (0..9).map(|_| 1.0 + 9.0 * next()).collect()).collect();
        let c: Vec<f64> = (0..9).map(|_| 5.0 + 5.0 * next()).collect();
        let spec: Vec<(&[f64], Relation, f64)> = rows.iter().map(|r| (r.as_slice(), Relation::Le, 100.0)).collect();
        let p = problem(Sense::Maximize, &c, &spec);
        let (x, s) = solve(&p);
        let base = p.objective(&x);
        for i in 0..6 {
            for (side, limit) in [(-1.0, s.rhs_ranges[i].0), (1.0, s.rhs_ranges[i].1)] {
                let delta = side * limit.min(50.0) * 0.99;
                let mut q = p.clone();
                q.rows[i].rhs += delta;
                let r = MicroLp.solve(&q, Limits { time: Duration::from_secs(5), mip_gap: 0.0 }, &RunContext::default()).unwrap();
                assert!((q.objective(&r.x) - base - delta * s.shadow_prices[i]).abs() < 1e-6 * base, "row {i}");
            }
        }
        for j in 0..9 {
            for (side, limit) in [(-1.0, s.cost_ranges[j].0), (1.0, s.cost_ranges[j].1)] {
                let mut q = p.clone();
                q.variables[j].cost += side * limit.min(50.0) * 0.99;
                let r = MicroLp.solve(&q, Limits { time: Duration::from_secs(5), mip_gap: 0.0 }, &RunContext::default()).unwrap();
                assert!((q.objective(&r.x) - q.objective(&x)).abs() < 1e-6 * base, "cost {j}");
            }
        }
    }
}
