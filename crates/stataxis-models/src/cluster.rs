//! K-Means++, agglomerative clustering, DBSCAN and silhouettes.

use stataxis_core::{t, tf};
use rayon::prelude::*;
use stataxis_core::rng::{open_uniform, seeded_rng};
use stataxis_core::{Merge, Result, RunContext, StatError};

/// Upper bound for algorithms that need every pairwise distance.
pub const MAX_PAIRWISE: usize = 5_000;

fn d2(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum()
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct KMeans {
    pub labels: Vec<usize>,
    pub centers: Vec<Vec<f64>>,
    pub inertia: f64,
    pub iterations: usize,
}

/// `x` holds one row per observation.
pub fn kmeans(x: &[Vec<f64>], k: usize, restarts: usize, ctx: &RunContext) -> Result<KMeans> {
    let n = x.len();
    if k < 1 || k > n {
        return Err(StatError::invalid(tf!("El número de grupos debe estar entre 1 y {}.", n)));
    }
    let runs: Vec<KMeans> = (0..restarts.max(1))
        .into_par_iter()
        .map(|r| kmeans_once(x, k, (k * 1_000 + r) as u64, ctx))
        .collect::<Result<_>>()?;
    let mut best = runs
        .into_iter()
        .min_by(|a, b| a.inertia.total_cmp(&b.inertia))
        .ok_or_else(|| StatError::NotConverged("K-Means".into()))?;
    // Stable numbering: clusters ordered by their first coordinate.
    let mut order: Vec<usize> = (0..k).collect();
    order.sort_by(|a, b| best.centers[*a].partial_cmp(&best.centers[*b]).unwrap_or(std::cmp::Ordering::Equal));
    let mut rank = vec![0; k];
    for (new, old) in order.iter().enumerate() {
        rank[*old] = new;
    }
    best.labels.iter_mut().for_each(|l| *l = rank[*l]);
    best.centers = order.iter().map(|o| best.centers[*o].clone()).collect();
    Ok(best)
}

fn kmeans_once(x: &[Vec<f64>], k: usize, stream: u64, ctx: &RunContext) -> Result<KMeans> {
    let (n, p) = (x.len(), x[0].len());
    let mut rng = seeded_rng(ctx.seed, stream);
    let mut centers = vec![x[((open_uniform(&mut rng) * n as f64) as usize).min(n - 1)].clone()];
    let mut dist: Vec<f64> = x.iter().map(|r| d2(r, &centers[0])).collect();
    while centers.len() < k {
        let total: f64 = dist.iter().sum();
        let mut target = open_uniform(&mut rng) * total;
        let mut pick = n - 1;
        for (i, d) in dist.iter().enumerate() {
            target -= d;
            if target <= 0.0 && *d > 0.0 {
                pick = i;
                break;
            }
        }
        centers.push(x[pick].clone());
        for (d, r) in dist.iter_mut().zip(x) {
            *d = d.min(d2(r, &x[pick]));
        }
    }
    let mut labels = vec![usize::MAX; n];
    let mut inertia = f64::INFINITY;
    let mut iterations = 0;
    for it in 1..=300 {
        ctx.check()?;
        iterations = it;
        let mut changed = false;
        let mut sums = vec![vec![0.0; p]; k];
        let mut counts = vec![0.0; k];
        inertia = 0.0;
        for (r, l) in x.iter().zip(&mut labels) {
            let (mut best, mut bd) = (0, f64::INFINITY);
            for (c, center) in centers.iter().enumerate() {
                let d = d2(r, center);
                if d < bd {
                    (best, bd) = (c, d);
                }
            }
            changed |= *l != best;
            *l = best;
            inertia += bd;
            counts[best] += 1.0;
            for (s, v) in sums[best].iter_mut().zip(r) {
                *s += v;
            }
        }
        if !changed {
            break;
        }
        for c in 0..k {
            if counts[c] > 0.0 {
                centers[c] = sums[c].iter().map(|s| s / counts[c]).collect();
            }
        }
    }
    Ok(KMeans { labels, centers, inertia, iterations })
}

/// Mean silhouette and the value of every observation. Labels equal to
/// `None` (noise) are ignored.
pub fn silhouette(x: &[Vec<f64>], labels: &[Option<usize>]) -> Option<(f64, Vec<f64>)> {
    let k = labels.iter().flatten().max()? + 1;
    let mut size = vec![0.0; k];
    labels.iter().flatten().for_each(|l| size[*l] += 1.0);
    if size.iter().filter(|s| **s > 0.0).count() < 2 {
        return None;
    }
    // A deterministic subsample keeps the cost bounded.
    let step = x.len().div_ceil(MAX_PAIRWISE).max(1);
    let idx: Vec<usize> = (0..x.len()).step_by(step).filter(|i| labels[*i].is_some()).collect();
    let values: Vec<f64> = idx
        .par_iter()
        .map(|i| {
            let own = labels[*i].unwrap_or(0);
            let mut sum = vec![0.0; k];
            let mut cnt = vec![0.0; k];
            for j in &idx {
                if let Some(l) = labels[*j] {
                    if i != j {
                        sum[l] += d2(&x[*i], &x[*j]).sqrt();
                        cnt[l] += 1.0;
                    }
                }
            }
            if cnt[own] == 0.0 {
                return 0.0;
            }
            let a = sum[own] / cnt[own];
            let b = (0..k)
                .filter(|c| *c != own && cnt[*c] > 0.0)
                .map(|c| sum[c] / cnt[c])
                .fold(f64::INFINITY, f64::min);
            if !b.is_finite() || a.max(b) == 0.0 {
                0.0
            } else {
                (b - a) / a.max(b)
            }
        })
        .collect();
    Some((values.iter().sum::<f64>() / values.len() as f64, values))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Linkage {
    #[default]
    Ward,
    Complete,
    Average,
}

/// Agglomerative clustering with the nearest-neighbour chain algorithm.
/// Node ids below `n` are observations; merge `i` creates node `n + i`.
pub fn hierarchical(x: &[Vec<f64>], linkage: Linkage, ctx: &RunContext) -> Result<Vec<Merge>> {
    let n = x.len();
    if n < 2 {
        return Err(StatError::insufficient(t!("el clustering jerárquico"), 2, n));
    }
    if n > MAX_PAIRWISE {
        return Err(StatError::invalid(tf!("El clustering jerárquico admite hasta {} filas y hay {}. Filtra los datos o usa K-Means.", MAX_PAIRWISE, n)));
    }
    let at = |i: usize, j: usize| {
        let (a, b) = if i > j { (i, j) } else { (j, i) };
        a * (a - 1) / 2 + b
    };
    let mut d: Vec<f64> = Vec::with_capacity(n * (n - 1) / 2);
    for i in 1..n {
        for j in 0..i {
            let v = d2(&x[i], &x[j]);
            // Ward works on squared distances.
            d.push(if linkage == Linkage::Ward { v } else { v.sqrt() });
        }
    }
    let mut size = vec![1.0; n];
    let mut active = vec![true; n];
    let mut raw: Vec<(usize, usize, f64)> = Vec::with_capacity(n - 1);
    let mut chain: Vec<usize> = Vec::new();
    while raw.len() < n - 1 {
        ctx.check()?;
        if chain.is_empty() {
            chain.extend(active.iter().position(|a| *a));
        }
        let Some(&a) = chain.last() else { break };
        let prev = (chain.len() > 1).then(|| chain[chain.len() - 2]);
        let mut best = prev.map_or((usize::MAX, f64::INFINITY), |p| (p, d[at(a, p)]));
        for j in 0..n {
            if j != a && active[j] {
                let v = d[at(a, j)];
                if v < best.1 {
                    best = (j, v);
                }
            }
        }
        let b = best.0;
        if Some(b) != prev {
            chain.push(b);
            continue;
        }
        chain.truncate(chain.len() - 2);
        let (keep, gone) = (a.min(b), a.max(b));
        let (na, nb) = (size[keep], size[gone]);
        for j in 0..n {
            if active[j] && j != keep && j != gone {
                let (da, db) = (d[at(keep, j)], d[at(gone, j)]);
                d[at(keep, j)] = match linkage {
                    Linkage::Complete => da.max(db),
                    Linkage::Average => (na * da + nb * db) / (na + nb),
                    Linkage::Ward => {
                        let nj = size[j];
                        ((na + nj) * da + (nb + nj) * db - nj * best.1) / (na + nb + nj)
                    }
                };
            }
        }
        active[gone] = false;
        size[keep] += size[gone];
        raw.push((keep, gone, if linkage == Linkage::Ward { best.1.max(0.0).sqrt() } else { best.1 }));
    }
    raw.sort_by(|a, b| a.2.total_cmp(&b.2));
    // Relabels with a union-find so ids follow the sorted order.
    let mut parent: Vec<usize> = (0..2 * n).collect();
    fn find(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    let mut count = vec![1usize; 2 * n];
    Ok(raw
        .into_iter()
        .enumerate()
        .map(|(i, (a, b, h))| {
            let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
            let id = n + i;
            parent[ra] = id;
            parent[rb] = id;
            count[id] = count[ra] + count[rb];
            Merge { left: ra.min(rb), right: ra.max(rb), height: h, size: count[id] }
        })
        .collect())
}

/// Flat clusters after undoing the last `k - 1` merges, numbered by first appearance.
pub fn cut_tree(merges: &[Merge], n: usize, k: usize) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..2 * n).collect();
    for (i, m) in merges.iter().enumerate().take(n - k.clamp(1, n)) {
        parent[m.left] = n + i;
        parent[m.right] = n + i;
    }
    let mut ids: Vec<usize> = Vec::new();
    (0..n)
        .map(|mut i| {
            while parent[i] != i {
                i = parent[i];
            }
            ids.iter().position(|v| *v == i).unwrap_or_else(|| {
                ids.push(i);
                ids.len() - 1
            })
        })
        .collect()
}

/// DBSCAN. Noise is reported as `None`.
pub fn dbscan(x: &[Vec<f64>], eps: f64, min_pts: usize, ctx: &RunContext) -> Result<Vec<Option<usize>>> {
    let n = x.len();
    if !(eps > 0.0 && eps.is_finite()) || min_pts < 1 {
        return Err(StatError::invalid(t!("DBSCAN necesita ε > 0 y minPts ≥ 1.")));
    }
    if n > 50_000 {
        return Err(StatError::invalid(t!("DBSCAN admite hasta 50.000 filas; filtra los datos o usa K-Means.")));
    }
    let e2 = eps * eps;
    // Sorting by the first coordinate limits the candidates to a window.
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|a, b| x[*a][0].total_cmp(&x[*b][0]));
    let first: Vec<f64> = order.iter().map(|i| x[*i][0]).collect();
    let neighbours = |pos: usize| -> Vec<usize> {
        let c = first[pos];
        let lo = first.partition_point(|v| *v < c - eps);
        let hi = first.partition_point(|v| *v <= c + eps);
        (lo..hi).filter(|q| d2(&x[order[pos]], &x[order[*q]]) <= e2).collect()
    };
    let mut label: Vec<Option<usize>> = vec![None; n];
    let mut visited = vec![false; n];
    let mut next = 0;
    for start in 0..n {
        if visited[start] {
            continue;
        }
        ctx.check()?;
        visited[start] = true;
        let seed = neighbours(start);
        if seed.len() < min_pts {
            continue;
        }
        label[start] = Some(next);
        let mut queue = seed;
        while let Some(q) = queue.pop() {
            if label[q].is_none() {
                label[q] = Some(next);
            }
            if !visited[q] {
                visited[q] = true;
                let nb = neighbours(q);
                if nb.len() >= min_pts {
                    queue.extend(nb.into_iter().filter(|r| !visited[*r] || label[*r].is_none()));
                }
            }
        }
        next += 1;
    }
    let mut out = vec![None; n];
    for (pos, l) in label.into_iter().enumerate() {
        out[order[pos]] = l;
    }
    Ok(out)
}

/// Distance of every point to its `k`-th neighbour, descending, to choose ε.
pub fn k_distances(x: &[Vec<f64>], k: usize) -> Vec<f64> {
    let step = x.len().div_ceil(2_000).max(1);
    let mut out: Vec<f64> = (0..x.len())
        .step_by(step)
        .collect::<Vec<_>>()
        .par_iter()
        .map(|i| {
            let mut d: Vec<f64> = x.iter().map(|r| d2(r, &x[*i])).collect();
            let k = k.min(d.len() - 1);
            d.select_nth_unstable_by(k, f64::total_cmp).1.sqrt()
        })
        .collect();
    out.sort_by(|a, b| b.total_cmp(a));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blobs() -> Vec<Vec<f64>> {
        let mut r = seeded_rng(5, 0);
        (0..90)
            .map(|i| {
                let c = [(0.0, 0.0), (10.0, 0.0), (0.0, 10.0)][i % 3];
                vec![c.0 + open_uniform(&mut r), c.1 + open_uniform(&mut r)]
            })
            .collect()
    }

    fn pure(labels: &[usize]) -> bool {
        (0..labels.len()).all(|i| labels[i] == labels[i % 3]) && labels[0] != labels[1] && labels[1] != labels[2] && labels[0] != labels[2]
    }

    #[test]
    fn every_algorithm_recovers_the_blobs() {
        let x = blobs();
        let ctx = RunContext::default();
        let km = kmeans(&x, 3, 5, &ctx).unwrap();
        assert!(pure(&km.labels));
        assert_eq!(km.labels, kmeans(&x, 3, 5, &ctx).unwrap().labels);
        let lab: Vec<Option<usize>> = km.labels.iter().map(|l| Some(*l)).collect();
        assert!(silhouette(&x, &lab).unwrap().0 > 0.85);
        for l in [Linkage::Ward, Linkage::Complete, Linkage::Average] {
            let m = hierarchical(&x, l, &ctx).unwrap();
            assert_eq!((m.len(), m[88].size), (89, 90));
            assert!(m.windows(2).all(|w| w[0].height <= w[1].height + 1e-12));
            assert!(pure(&cut_tree(&m, 90, 3)));
        }
        let mut noisy = x.clone();
        noisy.push(vec![50.0, 50.0]);
        let db = dbscan(&noisy, 1.5, 4, &ctx).unwrap();
        assert_eq!(db[90], None);
        assert!(pure(&db[..90].iter().map(|l| l.unwrap()).collect::<Vec<_>>()));
    }

    #[test]
    fn linkage_heights_by_hand() {
        let x = vec![vec![0.0], vec![1.0], vec![5.0]];
        let h = |l| hierarchical(&x, l, &RunContext::default()).unwrap()[1].height;
        assert_eq!(h(Linkage::Complete), 5.0);
        assert_eq!(h(Linkage::Average), 4.5);
        // Ward: sqrt(2 * 2*1/3) * |5 - 0.5|
        assert!((h(Linkage::Ward) - (4.0f64 / 3.0).sqrt() * 4.5).abs() < 1e-12);
    }
}
