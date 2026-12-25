//! Partial likelihood of the proportional hazards model, with late entries,
//! strata and tied events.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use stataxis_core::{t, Result, RunContext, StatError};
use stataxis_stats::dist::{chi2_sf, norm_quantile};

const CONTEXT: &str = t!("la regresión de Cox");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Ties {
    #[default]
    Efron,
    Breslow,
}

/// Rows of the model. Each one is at risk in `(start, stop]`.
#[derive(Debug, Clone)]
pub struct Data {
    pub start: Vec<f64>,
    pub stop: Vec<f64>,
    pub event: Vec<bool>,
    pub stratum: Vec<usize>,
    /// Matrix of the model by rows.
    pub x: Vec<f64>,
    pub p: usize,
    /// Row of the table from which each one comes, when they were split.
    pub owner: Vec<usize>,
    pub ties: Ties,
}

/// Order in which a stratum is walked, from the last event to the first.
struct Block {
    by_stop: Vec<usize>,
    by_start: Vec<usize>,
    times: Vec<(f64, Vec<usize>)>,
}

/// Sums over the risk set of an event time.
struct Sums {
    s0: f64,
    s1: Vec<f64>,
    s2: Vec<f64>,
}

impl Sums {
    fn new(p: usize, second: bool) -> Self {
        Self { s0: 0.0, s1: vec![0.0; p], s2: vec![0.0; if second { p * p } else { 0 }] }
    }
    fn clear(&mut self) {
        self.s0 = 0.0;
        self.s1.fill(0.0);
        self.s2.fill(0.0);
    }
    fn add(&mut self, r: f64, x: &[f64]) {
        self.s0 += r;
        for (s, v) in self.s1.iter_mut().zip(x) {
            *s += r * v;
        }
        if !self.s2.is_empty() {
            let p = x.len();
            for a in 0..p {
                let ra = r * x[a];
                for b in 0..=a {
                    self.s2[a * p + b] += ra * x[b];
                }
            }
        }
    }
}

/// One of the terms in which an event time enters the likelihood. Efron's
/// method takes one for each tied event and Breslow's a single one.
#[derive(Debug, Clone)]
pub struct Part {
    /// Share of the tied events that has already left the risk set.
    pub share: f64,
    pub weight: f64,
    /// Inverse of the sum of the risks.
    pub rate: f64,
    pub mean: Vec<f64>,
}

#[derive(Debug, Clone)]
pub struct Moment {
    pub stratum: usize,
    pub time: f64,
    pub deaths: Vec<usize>,
    pub parts: Vec<Part>,
}

impl Moment {
    pub fn hazard(&self) -> f64 {
        self.parts.iter().map(|p| p.weight * p.rate).sum()
    }
    /// Mean of the covariates over the risk set.
    pub fn mean(&self) -> Vec<f64> {
        let w: f64 = self.parts.iter().map(|p| p.weight).sum();
        (0..self.parts[0].mean.len()).map(|j| self.parts.iter().map(|p| p.weight * p.mean[j]).sum::<f64>() / w).collect()
    }
}

#[derive(Debug, Clone)]
pub struct Fit {
    pub beta: Vec<f64>,
    pub covariance: Vec<Vec<f64>>,
    pub null: f64,
    pub log_likelihood: f64,
    pub score: f64,
    /// Coefficients that grow without limit, with their sign.
    pub infinite: Vec<Option<f64>>,
    pub iterations: usize,
    /// Event times of each stratum, in ascending order.
    pub moments: Vec<Moment>,
    pub eta: Vec<f64>,
}

/// Inverse of a positive definite matrix, scaled by its diagonal first.
pub(crate) fn inverse(a: &[Vec<f64>]) -> Option<Vec<Vec<f64>>> {
    let p = a.len();
    let d: Vec<f64> = (0..p).map(|i| a[i][i].sqrt()).collect();
    if d.iter().any(|d| !(*d > 0.0 && d.is_finite())) {
        return None;
    }
    let mut l = vec![vec![0.0; p]; p];
    for i in 0..p {
        for j in 0..=i {
            let s = a[i][j] / (d[i] * d[j]) - (0..j).map(|k| l[i][k] * l[j][k]).sum::<f64>();
            if i == j {
                if s <= 1e-14 {
                    return None;
                }
                l[i][i] = s.sqrt();
            } else {
                l[i][j] = s / l[j][j];
            }
        }
    }
    // Inverse of the triangle and then of the matrix.
    let mut m = vec![vec![0.0; p]; p];
    for j in 0..p {
        for i in j..p {
            let e = if i == j { 1.0 } else { 0.0 };
            m[i][j] = (e - (j..i).map(|k| l[i][k] * m[k][j]).sum::<f64>()) / l[i][i];
        }
    }
    Some((0..p).map(|i| (0..p).map(|j| (i.max(j)..p).map(|k| m[k][i] * m[k][j]).sum::<f64>() / (d[i] * d[j])).collect()).collect())
}

pub(crate) fn times(a: &[Vec<f64>], v: &[f64]) -> Vec<f64> {
    a.iter().map(|r| r.iter().zip(v).map(|(a, b)| a * b).sum()).collect()
}
pub(crate) fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}
/// `v' A v` over some positions.
pub(crate) fn quadratic(a: &[Vec<f64>], v: &[f64]) -> f64 {
    dot(&times(a, v), v)
}
pub(crate) fn pick(a: &[Vec<f64>], k: &[usize]) -> Vec<Vec<f64>> {
    k.iter().map(|i| k.iter().map(|j| a[*i][*j]).collect()).collect()
}

impl Data {
    pub fn n(&self) -> usize {
        self.stop.len()
    }
    pub fn row(&self, i: usize) -> &[f64] {
        &self.x[i * self.p..(i + 1) * self.p]
    }
    pub fn events(&self) -> usize {
        self.event.iter().filter(|e| **e).count()
    }

    /// The same rows with some of the columns.
    pub fn select(&self, columns: &[usize]) -> Self {
        let x = (0..self.n()).flat_map(|i| columns.iter().map(move |j| self.x[i * self.p + j])).collect();
        Self { x, p: columns.len(), ..self.clone() }
    }

    fn blocks(&self) -> Vec<Block> {
        let strata = self.stratum.iter().max().map_or(0, |s| s + 1);
        let mut rows: Vec<Vec<usize>> = vec![vec![]; strata];
        for (i, s) in self.stratum.iter().enumerate() {
            rows[*s].push(i);
        }
        rows.into_iter()
            .map(|mut by_stop| {
                by_stop.sort_by(|a, b| self.stop[*b].total_cmp(&self.stop[*a]));
                let mut by_start: Vec<usize> = by_stop.iter().copied().filter(|i| self.start[*i] > f64::NEG_INFINITY).collect();
                by_start.sort_by(|a, b| self.start[*b].total_cmp(&self.start[*a]));
                let mut times: Vec<(f64, Vec<usize>)> = vec![];
                for i in by_stop.iter().copied().filter(|i| self.event[*i]) {
                    match times.last_mut() {
                        Some((t, d)) if *t == self.stop[i] => d.push(i),
                        _ => times.push((self.stop[i], vec![i])),
                    }
                }
                Block { by_stop, by_start, times }
            })
            .collect()
    }

    fn eta(&self, beta: &[f64]) -> Vec<f64> {
        (0..self.n()).map(|i| dot(self.row(i), beta)).collect()
    }

    /// Visits every event time with the terms it adds to the likelihood; the
    /// variances are only computed when asked for.
    fn walk(&self, blocks: &[Block], eta: &[f64], second: bool, mut visit: impl FnMut(usize, f64, &[usize], &Part, &[f64])) {
        let p = self.p;
        let shift = eta.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let risk: Vec<f64> = eta.iter().map(|e| (e - shift).exp()).collect();
        let (mut at, mut dead) = (Sums::new(p, second), Sums::new(p, second));
        let mut v = vec![0.0; if second { p * p } else { 0 }];
        for (stratum, b) in blocks.iter().enumerate() {
            at.clear();
            let (mut entered, mut left, mut peak) = (0, 0, 0.0f64);
            for (t, deaths) in &b.times {
                while entered < b.by_stop.len() && self.stop[b.by_stop[entered]] >= *t {
                    let i = b.by_stop[entered];
                    at.add(risk[i], self.row(i));
                    entered += 1;
                }
                peak = peak.max(at.s0);
                while left < b.by_start.len() && self.start[b.by_start[left]] >= *t {
                    let i = b.by_start[left];
                    at.add(-risk[i], self.row(i));
                    left += 1;
                }
                // Subtracting loses digits, so a set that shrank a lot is added again.
                if left > 0 && at.s0 < 1e-4 * peak {
                    at.clear();
                    for i in b.by_stop[..entered].iter().copied().filter(|i| self.start[*i] < *t) {
                        at.add(risk[i], self.row(i));
                    }
                    peak = at.s0;
                }
                dead.clear();
                for i in deaths {
                    dead.add(risk[*i], self.row(*i));
                }
                let d = deaths.len();
                let parts = if self.ties == Ties::Breslow { 1 } else { d };
                for k in 0..parts {
                    let share = k as f64 / d as f64;
                    let s0 = at.s0 - share * dead.s0;
                    let mean: Vec<f64> = at.s1.iter().zip(&dead.s1).map(|(a, b)| (a - share * b) / s0).collect();
                    if second {
                        for a in 0..p {
                            for c in 0..=a {
                                let m = (at.s2[a * p + c] - share * dead.s2[a * p + c]) / s0 - mean[a] * mean[c];
                                v[a * p + c] = m;
                                v[c * p + a] = m;
                            }
                        }
                    }
                    visit(stratum, *t, deaths, &Part { share, weight: if self.ties == Ties::Breslow { d as f64 } else { 1.0 }, rate: (-shift - s0.ln()).exp(), mean }, &v);
                }
            }
        }
    }

    /// Log-likelihood, its gradient and the information.
    fn derivatives(&self, blocks: &[Block], beta: &[f64]) -> (f64, Vec<f64>, Vec<Vec<f64>>, Vec<f64>) {
        let eta = self.eta(beta);
        let mut l: f64 = eta.iter().zip(&self.event).filter(|(_, e)| **e).map(|(e, _)| e).sum();
        let mut u = vec![0.0; self.p];
        for i in (0..self.n()).filter(|i| self.event[*i]) {
            u.iter_mut().zip(self.row(i)).for_each(|(u, x)| *u += x);
        }
        let mut info = vec![vec![0.0; self.p]; self.p];
        self.walk(blocks, &eta, true, |_, _, _, part, v| {
            l += part.weight * part.rate.ln();
            for a in 0..self.p {
                u[a] -= part.weight * part.mean[a];
                for c in 0..self.p {
                    info[a][c] += part.weight * v[a * self.p + c];
                }
            }
        });
        (l, u, info, eta)
    }

    /// Columns that are not a combination of the previous ones within the
    /// risk sets.
    pub fn independent(&self) -> Vec<usize> {
        let (_, _, a, _) = self.derivatives(&self.blocks(), &vec![0.0; self.p]);
        // What the columns vary at all, to tell a constant from rounding.
        let size: Vec<f64> = (0..self.p).map(|j| (0..self.n()).map(|i| self.x[i * self.p + j].powi(2)).sum::<f64>() / self.n() as f64).collect();
        let events = self.events() as f64;
        let mut keep: Vec<usize> = vec![];
        let mut l: Vec<Vec<f64>> = vec![];
        for j in 0..self.p {
            if a[j][j] <= 1e-12 * size[j] * events || a[j][j] <= 0.0 {
                continue;
            }
            let mut r: Vec<f64> = vec![];
            for (k, row) in keep.iter().zip(&l) {
                let s = a[j][*k] / (a[j][j] * a[*k][*k]).sqrt() - dot(&row[..r.len()], &r);
                r.push(s / row[r.len()]);
            }
            let rest = 1.0 - dot(&r, &r);
            if rest > 1e-9 {
                r.push(rest.sqrt());
                keep.push(j);
                l.push(r);
            }
        }
        keep
    }

    pub fn fit(&self, ctx: &RunContext) -> Result<Fit> {
        let (n, p) = (self.n(), self.p);
        let blocks = self.blocks();
        let sd: Vec<f64> = (0..p)
            .map(|j| {
                let v = |i: usize| self.x[i * p + j];
                let m = (0..n).map(v).sum::<f64>() / n as f64;
                ((0..n).map(|i| (v(i) - m).powi(2)).sum::<f64>() / n as f64).sqrt()
            })
            .collect();
        let failed = || StatError::NotConverged(CONTEXT.into());
        let mut beta = vec![0.0; p];
        let (mut l, mut u, mut info, mut eta) = self.derivatives(&blocks, &beta);
        let mut covariance = if p > 0 { inverse(&info).ok_or_else(failed)? } else { vec![] };
        let (null, score) = (l, quadratic(&covariance, &u));
        let mut infinite = vec![None; p];
        let mut iterations = 0;
        loop {
            if p == 0 {
                break;
            }
            ctx.check()?;
            let step = times(&covariance, &u);
            let gain = dot(&step, &u);
            if gain < 1e-9 * (1.0 + l.abs() * 1e-3) {
                // The likelihood no longer grows but the coefficient still
                // moves: its maximum is at infinity.
                for j in 0..p {
                    if (step[j] * sd[j]).abs() > 0.02 {
                        infinite[j] = Some(step[j].signum());
                    }
                }
            }
            if gain < 1e-18 * (1.0 + l.abs()) || infinite.iter().any(Option::is_some) {
                break;
            }
            iterations += 1;
            if iterations > 60 {
                return Err(failed());
            }
            let mut size = 1.0;
            loop {
                let trial: Vec<f64> = beta.iter().zip(&step).map(|(b, s)| b + size * s).collect();
                let next = self.derivatives(&blocks, &trial);
                if next.0.is_finite() && next.0 >= l - 1e-12 * (1.0 + l.abs()) {
                    beta = trial;
                    (l, u, info, eta) = next;
                    break;
                }
                size /= 2.0;
                if size < 1e-8 {
                    return Err(failed());
                }
            }
            covariance = inverse(&info).ok_or_else(failed)?;
        }
        let mut moments: Vec<Moment> = vec![];
        self.walk(&blocks, &eta, false, |stratum, time, deaths, part, _| match moments.last_mut() {
            Some(m) if m.stratum == stratum && m.time == time => m.parts.push(part.clone()),
            _ => moments.push(Moment { stratum, time, deaths: deaths.to_vec(), parts: vec![part.clone()] }),
        });
        moments.reverse();
        moments.sort_by_key(|m| m.stratum);
        Ok(Fit { beta, covariance, null, log_likelihood: l, score, infinite, iterations, moments, eta })
    }

    /// Values accumulated over the event times of the stratum of a row, up to
    /// a time that is included: hazard and hazard times the means.
    fn accumulated(&self, f: &Fit) -> Vec<(Vec<f64>, Vec<Vec<f64>>)> {
        let strata = self.stratum.iter().max().map_or(0, |s| s + 1);
        let mut out = vec![(vec![], vec![vec![0.0; self.p + 1]]); strata];
        for m in &f.moments {
            let (t, sums) = &mut out[m.stratum];
            let mut s = sums.last().cloned().unwrap_or_default();
            for part in &m.parts {
                let h = part.weight * part.rate;
                s[self.p] += h;
                s.iter_mut().zip(&part.mean).for_each(|(s, x)| *s += h * x);
            }
            t.push(m.time);
            sums.push(s);
        }
        out
    }

    /// Martingale residual and score residuals of every row.
    pub fn residuals(&self, f: &Fit) -> (Vec<f64>, Vec<Vec<f64>>) {
        let p = self.p;
        let sums = self.accumulated(f);
        let mut martingale = vec![0.0; self.n()];
        let mut score = vec![vec![0.0; p]; self.n()];
        for i in 0..self.n() {
            let (t, s) = &sums[self.stratum[i]];
            let (a, b) = (&s[t.partition_point(|t| *t <= self.start[i])], &s[t.partition_point(|t| *t <= self.stop[i])]);
            let (r, x) = (f.eta[i].exp(), self.row(i));
            let h = b[p] - a[p];
            martingale[i] = -r * h;
            for j in 0..p {
                score[i][j] = -r * (x[j] * h - (b[j] - a[j]));
            }
        }
        for m in &f.moments {
            let mean = m.mean();
            for i in &m.deaths {
                let (r, x) = (f.eta[*i].exp(), self.row(*i));
                martingale[*i] += 1.0;
                for j in 0..p {
                    score[*i][j] += x[j] - mean[j];
                }
                // Tied events leave the risk set little by little.
                for part in m.parts.iter().filter(|p| p.share > 0.0) {
                    let h = r * part.share * part.weight * part.rate;
                    martingale[*i] += h;
                    for j in 0..p {
                        score[*i][j] += h * (x[j] - part.mean[j]);
                    }
                }
            }
        }
        (martingale, score)
    }

    /// Adds the rows that come from the same one.
    pub fn collapse(&self, v: &[Vec<f64>], group: &[usize]) -> Vec<Vec<f64>> {
        let mut out = vec![vec![0.0; self.p]; group.iter().max().map_or(0, |g| g + 1)];
        for (r, o) in v.iter().zip(&self.owner) {
            out[group[*o]].iter_mut().zip(r).for_each(|(a, b)| *a += b);
        }
        out
    }

    /// Test of the interaction of the covariates with a function of time, one
    /// value for each moment, and its value for the chosen columns.
    pub fn proportionality(&self, f: &Fit, g: &[f64], groups: &[Vec<usize>]) -> Vec<Option<f64>> {
        let p = self.p;
        let (mut u, mut cross, mut own) = (vec![0.0; p], vec![vec![0.0; p]; p], vec![vec![0.0; p]; p]);
        let mut at: std::collections::HashMap<(usize, u64), f64> = std::collections::HashMap::new();
        for (m, g) in f.moments.iter().zip(g) {
            at.insert((m.stratum, m.time.to_bits()), *g);
            for i in &m.deaths {
                u.iter_mut().zip(self.row(*i)).for_each(|(u, x)| *u += g * x);
            }
        }
        self.walk(&self.blocks(), &f.eta, true, |s, t, _, part, v| {
            let g = at[&(s, t.to_bits())];
            for a in 0..p {
                u[a] -= g * part.weight * part.mean[a];
                for c in 0..p {
                    let w = part.weight * v[a * p + c];
                    cross[a][c] += g * w;
                    own[a][c] += g * g * w;
                }
            }
        });
        // What the coefficients do not explain already.
        let vc: Vec<Vec<f64>> = (0..p).map(|a| (0..p).map(|c| (0..p).map(|k| f.covariance[a][k] * cross[k][c]).sum()).collect()).collect();
        let left: Vec<Vec<f64>> = (0..p).map(|a| (0..p).map(|c| own[a][c] - (0..p).map(|k| cross[k][a] * vc[k][c]).sum::<f64>()).collect()).collect();
        groups.iter().map(|k| inverse(&pick(&left, k)).map(|v| quadratic(&v, &k.iter().map(|j| u[*j]).collect::<Vec<_>>()))).collect()
    }

    /// Schoenfeld residuals of every event, by moments.
    pub fn schoenfeld(&self, f: &Fit) -> Vec<(usize, Vec<f64>)> {
        f.moments.iter().enumerate().flat_map(|(k, m)| { let mean = m.mean(); m.deaths.iter().map(move |i| (k, self.row(*i).iter().zip(&mean).map(|(x, m)| x - m).collect())).collect::<Vec<_>>() }).collect()
    }

    /// Harrell's concordance and its standard error by the infinitesimal
    /// jackknife over the groups of rows.
    pub fn concordance(&self, f: &Fit, group: &[usize]) -> Option<(f64, f64)> {
        let n = self.n();
        let mut levels = f.eta.clone();
        levels.sort_by(f64::total_cmp);
        // Predictions that only differ in rounding are the same one.
        let spread = 1e-9 * (1.0 + levels[n - 1].abs().max(levels[0].abs()));
        levels.dedup_by(|a, b| (*a - *b).abs() <= spread);
        let rank: Vec<usize> = f.eta.iter().map(|e| levels.partition_point(|l| *l < e - spread).min(levels.len() - 1)).collect();
        // For every row: partners in its favour, against and with the same risk.
        let mut count = vec![[0.0f64; 3]; n];
        for b in self.blocks() {
            let mut tree = Fenwick::new(levels.len());
            let mut own = vec![0.0; levels.len()];
            let (mut entered, mut left) = (0, 0);
            for (t, deaths) in &b.times {
                while entered < b.by_stop.len() && self.stop[b.by_stop[entered]] >= *t {
                    let i = b.by_stop[entered];
                    // The events of this time wait until it has been counted.
                    if !(self.event[i] && self.stop[i] == *t) {
                        tree.add(rank[i], 1.0);
                        own[rank[i]] += 1.0;
                    }
                    entered += 1;
                }
                while left < b.by_start.len() && self.start[b.by_start[left]] >= *t {
                    let i = b.by_start[left];
                    tree.add(rank[i], -1.0);
                    own[rank[i]] -= 1.0;
                    left += 1;
                }
                let all = tree.below(levels.len());
                for i in deaths {
                    let (low, same) = (tree.below(rank[*i]), own[rank[*i]]);
                    count[*i][0] += low;
                    count[*i][1] += all - low - same;
                    count[*i][2] += same;
                }
                for i in deaths {
                    tree.add(rank[*i], 1.0);
                    own[rank[*i]] += 1.0;
                }
            }
            // The other member of each pair: events during the time at risk.
            let mut asks: Vec<(f64, bool, usize, f64)> = vec![];
            for i in &b.by_stop {
                asks.push((self.stop[*i], !self.event[*i], *i, 1.0));
                if self.start[*i] > f64::NEG_INFINITY {
                    asks.push((self.start[*i], true, *i, -1.0));
                }
            }
            asks.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let mut tree = Fenwick::new(levels.len());
            own.fill(0.0);
            let mut next = b.times.iter().rev().peekable();
            for (t, included, i, sign) in asks {
                while next.peek().is_some_and(|(e, _)| *e < t || (included && *e == t)) {
                    for d in &next.next().expect("peeked").1 {
                        tree.add(rank[*d], 1.0);
                        own[rank[*d]] += 1.0;
                    }
                }
                let (low, same, all) = (tree.below(rank[i]), own[rank[i]], tree.below(levels.len()));
                count[i][0] += sign * (all - low - same);
                count[i][1] += sign * low;
                count[i][2] += sign * same;
            }
        }
        let total = count.iter().fold([0.0; 3], |a, c| [a[0] + c[0], a[1] + c[1], a[2] + c[2]]).map(|v| v / 2.0);
        let pairs: f64 = total.iter().sum();
        if pairs == 0.0 {
            return None;
        }
        let c = (total[0] + total[2] / 2.0) / pairs;
        let mut influence = vec![0.0; group.iter().max().map_or(0, |g| g + 1)];
        for (i, k) in count.iter().enumerate() {
            influence[group[self.owner[i]]] += (k[0] + k[2] / 2.0 - c * k.iter().sum::<f64>()) / pairs;
        }
        Some((c, influence.iter().map(|v| v * v).sum::<f64>().sqrt()))
    }

    /// Cuts every row at the event times of its stratum, so that a covariate
    /// can change with time.
    pub fn split(&self, limit: usize) -> Option<Self> {
        let times: Vec<Vec<f64>> = self.blocks().iter().map(|b| b.times.iter().rev().map(|t| t.0).collect()).collect();
        let mut out = Self { start: vec![], stop: vec![], event: vec![], stratum: vec![], x: vec![], owner: vec![], ..*self };
        for i in 0..self.n() {
            let t = &times[self.stratum[i]];
            let mut from = self.start[i];
            let inside = &t[t.partition_point(|t| *t <= from)..t.partition_point(|t| *t < self.stop[i])];
            for to in inside.iter().copied().chain([self.stop[i]]) {
                out.start.push(from);
                out.stop.push(to);
                out.event.push(self.event[i] && to == self.stop[i]);
                out.stratum.push(self.stratum[i]);
                out.owner.push(self.owner[i]);
                out.x.extend_from_slice(self.row(i));
                from = to;
            }
            if out.stop.len() > limit {
                return None;
            }
        }
        Some(out)
    }
}

/// Counts of the ranks below a given one.
struct Fenwick(Vec<f64>);
impl Fenwick {
    fn new(n: usize) -> Self {
        Self(vec![0.0; n + 1])
    }
    fn add(&mut self, i: usize, v: f64) {
        let mut k = i + 1;
        while k < self.0.len() {
            self.0[k] += v;
            k += k & k.wrapping_neg();
        }
    }
    fn below(&self, i: usize) -> f64 {
        let (mut k, mut s) = (i, 0.0);
        while k > 0 {
            s += self.0[k];
            k &= k - 1;
        }
        s
    }
}

/// Function of time in the test of proportional hazards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Transform {
    /// Uno menos la supervivencia de Kaplan-Meier justo antes de cada evento.
    #[default]
    Km,
    Identity,
    /// Orden del tiempo entre todos los observados.
    Rank,
    Log,
}

impl Transform {
    /// Value at every moment, centred over the events.
    pub fn values(self, d: &Data, f: &Fit) -> Result<Vec<f64>> {
        let t: Vec<f64> = f.moments.iter().map(|m| m.time).collect();
        let mut g: Vec<f64> = match self {
            Self::Identity => t,
            Self::Log => {
                if t.iter().any(|t| *t <= 0.0) {
                    return Err(StatError::invalid(t!("Hay eventos en el tiempo 0 o antes: no se puede usar su logaritmo.")));
                }
                t.iter().map(|t| t.ln()).collect()
            }
            Self::Rank => {
                let mut all = d.stop.clone();
                all.sort_by(f64::total_cmp);
                t.iter().map(|t| { let (a, b) = (all.partition_point(|x| x < t), all.partition_point(|x| x <= t)); (a + b + 1) as f64 / 2.0 }).collect()
            }
            Self::Km => {
                // All the strata together, with late entries.
                let mut stop: Vec<f64> = d.stop.clone();
                stop.sort_by(f64::total_cmp);
                let mut start: Vec<f64> = d.start.clone();
                start.sort_by(f64::total_cmp);
                let mut events: Vec<f64> = d.stop.iter().zip(&d.event).filter(|(_, e)| **e).map(|(t, _)| *t).collect();
                events.sort_by(f64::total_cmp);
                let (mut s, mut before, mut i) = (1.0, vec![], 0);
                while i < events.len() {
                    let t = events[i];
                    let dead = events.partition_point(|x| *x <= t) - i;
                    before.push((t, 1.0 - s));
                    let at_risk = start.partition_point(|x| *x < t) - stop.partition_point(|x| *x < t);
                    s *= 1.0 - dead as f64 / at_risk as f64;
                    i += dead;
                }
                t.iter().map(|t| before[before.partition_point(|b| b.0 < *t)].1).collect()
            }
        };
        let events: f64 = f.moments.iter().map(|m| m.deaths.len() as f64).sum();
        let mean = g.iter().zip(&f.moments).map(|(g, m)| g * m.deaths.len() as f64).sum::<f64>() / events;
        g.iter_mut().for_each(|g| *g -= mean);
        Ok(g)
    }
}

/// Predicted survival after each event time.
#[derive(Debug, Clone)]
pub struct Curve {
    pub time: Vec<f64>,
    pub hazard: Vec<f64>,
    pub error: Vec<f64>,
}

impl Curve {
    /// Survival and its interval after a time, through the logarithm of the
    /// cumulative hazard.
    pub fn at(&self, k: usize, z: f64) -> [f64; 3] {
        let (h, e) = (self.hazard[k], self.error[k]);
        if h <= 0.0 {
            return [1.0; 3];
        }
        [0.0, z, -z].map(|z| (-h * (z * e / h).exp()).exp())
    }
    pub fn when(&self, time: f64) -> Option<usize> {
        self.time.partition_point(|t| *t <= time).checked_sub(1)
    }
    /// First times at which the survival and its limits go down to a level.
    pub fn quantile(&self, level: f64, z: f64) -> [f64; 3] {
        [0, 1, 2].map(|c| (0..self.time.len()).find(|k| self.at(*k, z)[c] <= level + 1e-12).map_or(f64::INFINITY, |k| self.time[k]))
    }
}

impl Fit {
    pub fn df(&self) -> f64 {
        self.beta.len() as f64
    }
    pub fn likelihood_ratio(&self) -> f64 {
        2.0 * (self.log_likelihood - self.null)
    }
    pub fn aic(&self) -> f64 {
        2.0 * self.df() - 2.0 * self.log_likelihood
    }
    pub fn errors(&self) -> Vec<f64> {
        (0..self.beta.len()).map(|j| self.covariance[j][j].sqrt()).collect()
    }
    /// Wald test of some coefficients with a given covariance.
    pub fn wald(&self, covariance: &[Vec<f64>], k: &[usize]) -> Option<(f64, f64)> {
        if k.is_empty() || k.iter().any(|j| self.infinite[*j].is_some()) {
            return None;
        }
        let v = inverse(&pick(covariance, k))?;
        let chi = quadratic(&v, &k.iter().map(|j| self.beta[*j]).collect::<Vec<_>>());
        Some((chi, chi2_sf(chi, k.len() as f64)))
    }

    /// Cumulative hazard in a stratum for covariates that may depend on time.
    pub fn curve(&self, covariance: &[Vec<f64>], stratum: usize, x: impl Fn(f64) -> Vec<f64>) -> Curve {
        let p = self.beta.len();
        let (mut h, mut own, mut q) = (0.0, 0.0, vec![0.0; p]);
        let mut out = Curve { time: vec![], hazard: vec![], error: vec![] };
        for m in self.moments.iter().filter(|m| m.stratum == stratum) {
            let x = x(m.time);
            let r = dot(&x, &self.beta).exp();
            for part in &m.parts {
                let dh = r * part.weight * part.rate;
                h += dh;
                own += dh * r * part.rate;
                for j in 0..p {
                    q[j] += dh * (x[j] - part.mean[j]);
                }
            }
            out.time.push(m.time);
            out.hazard.push(h);
            out.error.push((own + quadratic(covariance, &q)).max(0.0).sqrt());
        }
        out
    }
}

pub fn deviance_residual(martingale: f64, event: f64) -> f64 {
    let rest = (event - martingale).max(1e-300);
    let d = -2.0 * (martingale + if event > 0.0 { event * (rest / event).ln() } else { 0.0 });
    martingale.signum() * d.max(0.0).sqrt()
}

pub fn quantile(confidence: f64) -> f64 {
    norm_quantile(0.5 + confidence / 2.0)
}
